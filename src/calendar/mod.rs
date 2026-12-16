//! Economic calendar providers.
//!
//! Unlike the streaming [`NewsSource`](crate::source::NewsSource) trait, the
//! calendar is a one-shot "give me every event in a time range" fetch, so it
//! lives as a small enum dispatch over two provider functions instead of a
//! trait + registry. Each provider owns its endpoint and parse logic.

pub mod investing;
pub mod wscn;

use chrono::{DateTime, Utc};
use reqwest::Client;

use crate::error::NewsError;
use crate::sources::fetch::{self, retry_on_rate_limit};
use futures::future::Either;

/// Retries a provider gives it when the upstream reports a rate limit.
const RETRIES_ON_THROTTLE: u32 = 1;
/// Wait when a throttle carries no `Retry-After`.
const THROTTLE_FLOOR: std::time::Duration = std::time::Duration::from_millis(500);
/// Never wait longer than this for a foreground calendar read, whatever the
/// upstream asked for.
const THROTTLE_CAP: std::time::Duration = std::time::Duration::from_secs(3);

/// A single normalized economic-calendar event.
#[derive(Debug, Clone)]
pub struct CalendarEvent {
    /// When the event is scheduled / was published (UTC).
    pub time: DateTime<Utc>,
    /// Localized country name, e.g. `"中国"`. Investing.com's API does not
    /// expose a name, so it is empty there and [`CalendarEvent::currency`]
    /// carries the region hint instead.
    pub country: String,
    /// ISO currency code when the source provides it (Investing.com), else "".
    pub currency: String,
    /// Importance on a 1..=4 scale, higher = more market-moving. Investing.com
    /// levels are mapped low→1, medium→2, high→3; Wallstreetcn passes 1..=4.
    pub importance: u8,
    /// Event name (reference period folded in when the source reports it
    /// separately, e.g. Investing.com's "Jul").
    pub title: String,
    pub actual: Option<String>,
    pub forecast: Option<String>,
    pub previous: Option<String>,
    /// Provider id, e.g. `"investing"` / `"wallstreetcn"`.
    pub source: &'static str,
}

/// Which economic-calendar provider to fetch from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CalendarSource {
    /// https://www.investing.com/economic-calendar
    #[default]
    Investing,
    /// https://wallstreetcn.com/calendar
    Wallstreetcn,
}

/// Outcome of [`CalendarSource::fetch_with_fallback`]: the events plus which
/// provider actually served them and whether a fallback happened, so callers can
/// surface it in their own words.
#[derive(Debug)]
pub struct CalendarFetch {
    /// The fetched events, sorted chronologically.
    pub events: Vec<CalendarEvent>,
    /// The provider that actually served the data.
    pub served: CalendarSource,
    pub fell_back: bool,
}

impl CalendarFetch {
    /// Whether the primary provider failed and we fell back to the secondary.
    pub fn fell_back(&self) -> bool {
        self.fell_back
    }

    /// The provider that was asked for, when a fallback happened.
    ///
    /// The library reports the *fact* (`fell_back`, [`Self::served`], this) and
    /// leaves the sentence to the frontend: the CLI prints one, the TUI prints the
    /// entry from its own language table. A canonical string here only ever drifted
    /// from those.
    pub fn fell_back_from(&self) -> Option<CalendarSource> {
        self.fell_back.then(|| {
            CalendarSource::CHAIN
                .iter()
                .find(|p| p.fallback() == Some(self.served))
                .copied()
        })?
    }
}

impl CalendarSource {
    /// The providers in preference order. A request for one of them falls back to
    /// whichever comes *next in this list*, so "Investing first, Wallstreetcn as
    /// backup" is a property of one declaration rather than an `if` in the fetch
    /// path — and adding a third provider is one variant here.
    pub const CHAIN: &'static [CalendarSource] = &[Self::Investing, Self::Wallstreetcn];

    /// Parse a config/CLI string into a `CalendarSource`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "investing" => Some(Self::Investing),
            "wallstreetcn" | "wscn" => Some(Self::Wallstreetcn),
            _ => None,
        }
    }

    /// Stable identifier.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Investing => "investing",
            Self::Wallstreetcn => "wallstreetcn",
        }
    }

    /// Human-readable provider name for display.
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Investing => "Investing.com",
            Self::Wallstreetcn => "华尔街见闻",
        }
    }

    /// Where this provider is read from.
    pub fn endpoint(&self) -> &'static str {
        match self {
            Self::Investing => investing::ENDPOINT,
            Self::Wallstreetcn => wscn::ENDPOINT,
        }
    }

    /// The provider to try when this one fails, or `None` for the last link.
    fn fallback(&self) -> Option<Self> {
        let me = Self::CHAIN.iter().position(|p| p == self)?;
        Self::CHAIN.get(me + 1).copied()
    }

    /// Fetch from this provider alone (`time` in `[start, end]`), sorted
    /// chronologically. Transport comes in as a dependency so a caller (or test)
    /// controls timeouts and origins.
    pub async fn fetch(
        &self,
        client: &Client,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<CalendarEvent>, NewsError> {
        self.fetch_at(client, self.endpoint(), start, end).await
    }

    async fn fetch_at(
        &self,
        client: &Client,
        endpoint: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<CalendarEvent>, NewsError> {
        let read = || match self {
            Self::Investing => Either::Left(investing::fetch(client, endpoint, start, end)),
            Self::Wallstreetcn => Either::Right(wscn::fetch(client, endpoint, start, end)),
        };
        // A throttle gets one more try before the chain moves to the next
        // provider, and the wait is capped: this is a startup banner, so sitting
        // for a Cloudflare `Retry-After` of a minute would be worse than the
        // fallback it delayed.
        let mut events = retry_on_rate_limit(
            RETRIES_ON_THROTTLE,
            fetch::capped_backoff(THROTTLE_FLOOR, THROTTLE_CAP),
            read,
        )
        .await?;
        events.sort_by_key(|e| e.time);
        Ok(events)
    }

    /// Fetch honoring the domain guarantee: when this provider fails, retry
    /// against the next link of [`Self::CHAIN`]. (Investing.com sits behind
    /// Cloudflare and often 403s a plain client.) The fallback is owned here in
    /// the calendar module, so any consumer — CLI, TUI, or a future quant
    /// backend — gets it for free from a single method call.
    ///
    /// Unlike [`Self::fetch`], which is a single provider's promise.
    pub async fn fetch_with_fallback(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<CalendarFetch, String> {
        let client = fetch::feed_client();
        self.fetch_via(
            &client,
            &|src: CalendarSource| src.endpoint().to_string(),
            start,
            end,
        )
        .await
    }

    /// The fallback chain with each provider's origin resolved by `endpoint`.
    ///
    /// This is the seam the tests use to point the chain at mock servers: the
    /// mapping is keyed by provider, so a test cannot pair one provider's URL
    /// with another's fetch function by position.
    pub async fn fetch_via(
        &self,
        client: &Client,
        endpoint: &(dyn Fn(CalendarSource) -> String + Sync),
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<CalendarFetch, String> {
        match self.fetch_at(client, &endpoint(*self), start, end).await {
            Ok(events) => Ok(CalendarFetch {
                events,
                served: *self,
                fell_back: false,
            }),
            Err(first) => {
                let Some(next) = self.fallback() else {
                    return Err(format!("{}: {first}", self.name()));
                };
                match next.fetch_at(client, &endpoint(next), start, end).await {
                    Ok(events) => Ok(CalendarFetch {
                        events,
                        served: next,
                        fell_back: true,
                    }),
                    // Both links failed: name both, so a user can tell which one
                    // to go look at.
                    Err(second) => Err(format!(
                        "{}: {first}; {}: {second}",
                        self.name(),
                        next.name()
                    )),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    /// Minimal Investing.com payload that parses to one event.
    const INVESTING_BODY: &str = r#"{
        "events":[{"event_id":1,"long_name":"Test Event","importance":"high","currency":"USD"}],
        "occurrences":[{"occurrence_id":1,"event_id":1,"occurrence_time":"2026-08-16T22:30:00Z","actual":1,"forecast":2,"previous":3,"reference_period":"Jul"}]
    }"#;

    /// Minimal Wallstreetcn payload that parses to one event.
    const WSCN_BODY: &str = r#"{"code":0,"message":"","data":{"items":[
        {"id":1,"public_date":1786410605,"country":"中国","title":"测试事件","importance":3,"actual":"1","forecast":"2","previous":"3"}
    ]}}"#;

    fn client() -> Client {
        fetch::feed_client()
    }

    /// Resolve each provider to a local mock's URL.
    fn mock<'a>(
        inv: &'a httptest::Server,
        wscn: &'a httptest::Server,
    ) -> impl Fn(CalendarSource) -> String + 'a {
        move |src| match src {
            CalendarSource::Investing => inv.url_str("/i"),
            CalendarSource::Wallstreetcn => wscn.url_str("/w"),
        }
    }

    #[test]
    fn the_chain_is_the_fallback_order() {
        // Both facts the fetch path relies on, stated as data.
        assert_eq!(
            CalendarSource::Investing.fallback(),
            Some(CalendarSource::Wallstreetcn)
        );
        assert_eq!(CalendarSource::Wallstreetcn.fallback(), None);
        assert_eq!(CalendarSource::Investing.endpoint(), investing::ENDPOINT);
        assert_eq!(CalendarSource::Wallstreetcn.endpoint(), wscn::ENDPOINT);
    }

    #[test]
    fn parse_well_known_and_unknown() {
        assert_eq!(
            CalendarSource::parse("investing"),
            Some(CalendarSource::Investing)
        );
        assert_eq!(
            CalendarSource::parse("wallstreetcn"),
            Some(CalendarSource::Wallstreetcn)
        );
        // "wscn" is accepted as an alias for the wallstreetcn provider.
        assert_eq!(
            CalendarSource::parse("wscn"),
            Some(CalendarSource::Wallstreetcn)
        );
        assert_eq!(CalendarSource::parse("bogus"), None);
    }

    #[test]
    fn names_and_display_names() {
        assert_eq!(CalendarSource::Investing.name(), "investing");
        assert_eq!(CalendarSource::Wallstreetcn.name(), "wallstreetcn");
        assert_eq!(CalendarSource::Investing.display_name(), "Investing.com");
        assert_eq!(CalendarSource::Wallstreetcn.display_name(), "华尔街见闻");
    }

    #[tokio::test]
    async fn investing_primary_succeeds_without_fallback() {
        let inv = Server::run();
        inv.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body(INVESTING_BODY.to_string())),
        );
        let mut wscn = Server::run();
        wscn.expect(
            Expectation::matching(any())
                .times(0)
                .respond_with(status_code(200).body(WSCN_BODY.to_string())),
        );
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();

        let got = CalendarSource::Investing
            .fetch_via(&client(), &mock(&inv, &wscn), start, end)
            .await
            .expect("fetch");
        assert!(!got.fell_back(), "primary success must not fall back");
        assert_eq!(got.fell_back_from(), None);
        assert_eq!(got.served, CalendarSource::Investing);
        assert_eq!(got.events.len(), 1);
        assert_eq!(got.events[0].source, "investing");
        wscn.verify_and_clear();
    }

    #[tokio::test]
    async fn a_throttle_is_asked_again_before_the_chain_moves_on() {
        // `times(2)`, not `times(1)`: a 429 now gets the single retry the news
        // sources already had before the chain falls through to Wallstreetcn. A
        // 403 still falls back immediately — see
        // `investing_failure_falls_back_to_wallstreetcn`.
        let mut inv = Server::run();
        inv.expect(
            Expectation::matching(any())
                .times(2)
                .respond_with(status_code(429).body("{}".to_string())),
        );
        let wscn = Server::run();
        wscn.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body(WSCN_BODY.to_string())),
        );
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();

        let got = CalendarSource::Investing
            .fetch_via(&client(), &mock(&inv, &wscn), start, end)
            .await
            .expect("the fallback answers");
        assert!(got.fell_back(), "two throttles means the chain moves on");
        assert_eq!(got.served, CalendarSource::Wallstreetcn);
        inv.verify_and_clear();
    }

    #[tokio::test]
    async fn a_long_retry_after_hint_is_capped_for_a_foreground_read() {
        // `Retry-After: 3600` must not stall a startup banner for an hour when the
        // point of the error is that the other provider answers right now.
        let mut inv = Server::run();
        inv.expect(
            Expectation::matching(any()).times(2).respond_with(
                status_code(429)
                    .insert_header("retry-after", "3600")
                    .body("{}".to_string()),
            ),
        );
        let wscn = Server::run();
        wscn.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body(WSCN_BODY.to_string())),
        );
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();

        let began = std::time::Instant::now();
        let got = CalendarSource::Investing
            .fetch_via(&client(), &mock(&inv, &wscn), start, end)
            .await
            .expect("falls back");
        assert!(got.fell_back());
        assert!(
            began.elapsed() < THROTTLE_CAP * 2 + std::time::Duration::from_secs(1),
            "slept {:?}; the cap was not applied",
            began.elapsed()
        );
        inv.verify_and_clear();
    }

    #[test]
    fn capped_backoff_honours_the_hint_but_never_exceeds_the_cap() {
        let backoff = fetch::capped_backoff(THROTTLE_FLOOR, THROTTLE_CAP);
        assert_eq!(backoff(None), THROTTLE_FLOOR, "no hint means the floor");
        assert_eq!(
            backoff(Some(1)),
            std::time::Duration::from_secs(1),
            "a short hint is kept"
        );
        assert_eq!(backoff(Some(3600)), THROTTLE_CAP, "a long hint is capped");
    }

    #[tokio::test]
    async fn investing_failure_falls_back_to_wallstreetcn() {
        let inv = Server::run();
        inv.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(403).body("403".to_string())),
        );
        let wscn = Server::run();
        wscn.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body(WSCN_BODY.to_string())),
        );
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();

        let got = CalendarSource::Investing
            .fetch_via(&client(), &mock(&inv, &wscn), start, end)
            .await
            .expect("fallback should succeed");
        assert!(got.fell_back(), "403 on primary must trigger fallback");
        assert_eq!(got.fell_back_from(), Some(CalendarSource::Investing));
        assert_eq!(got.served, CalendarSource::Wallstreetcn);
        assert_eq!(got.events.len(), 1);
        assert_eq!(got.events[0].source, "wallstreetcn");
    }

    #[tokio::test]
    async fn both_providers_failing_surfaces_combined_error() {
        let inv = Server::run();
        inv.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(403).body("403".to_string())),
        );
        let wscn = Server::run();
        wscn.expect(
            // The secondary provider is asked too, so it sees its own retry.
            Expectation::matching(any())
                .times(2)
                .respond_with(status_code(429).body("{}".to_string())),
        );
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();

        let err = CalendarSource::Investing
            .fetch_via(&client(), &mock(&inv, &wscn), start, end)
            .await
            .expect_err("both failing must error");
        // The combined message names both providers so the user can tell what broke.
        assert!(err.contains("investing:"), "got: {err}");
        assert!(err.contains("wallstreetcn:"), "got: {err}");
    }

    #[tokio::test]
    async fn wallstreetcn_direct_has_no_fallback() {
        // Requesting Wallstreetcn directly never falls back to Investing, even
        // if Wallstreetcn itself fails.
        let mut wscn = Server::run();
        wscn.expect(
            Expectation::matching(any())
                .times(2)
                .respond_with(status_code(429).body("{}".to_string())),
        );
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();

        let err = CalendarSource::Wallstreetcn
            .fetch_via(&client(), &mock(&wscn, &wscn), start, end)
            .await
            .expect_err("direct failure must not silently retry Investing");
        assert!(!err.contains("investing:"), "got: {err}");
        wscn.verify_and_clear();
    }
}
