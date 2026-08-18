//! Economic calendar providers.
//!
//! Unlike the streaming [`NewsSource`](crate::source::NewsSource) trait, the
//! calendar is a one-shot "give me every event in a time range" fetch, so it
//! lives as a small enum dispatch over two provider functions instead of a
//! trait + registry. Each provider owns its endpoint and parse logic.

pub mod investing;
pub mod wscn;

use chrono::{DateTime, Utc};

use crate::error::NewsError;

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

impl CalendarSource {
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

    /// Fetch from a single provider (`time` in `[start, end]`), sorted
    /// chronologically. This is the low-level one-shot fetch: it does **not**
    /// fall back. Callers that want the Investing→Wallstreetcn guarantee should
    /// use [`CalendarSource::fetch_with_fallback`] instead.
    pub async fn fetch(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<CalendarEvent>, NewsError> {
        let client = crate::sources::http::shared_client();
        let mut events = match self {
            Self::Investing => investing::fetch(&client, investing::ENDPOINT, start, end).await?,
            Self::Wallstreetcn => wscn::fetch(&client, wscn::ENDPOINT, start, end).await?,
        };
        events.sort_by_key(|e| e.time);
        Ok(events)
    }

    /// Fetch honoring the domain guarantee: when `self == Investing`, a failure
    /// automatically retries against Wallstreetcn (Investing.com sits behind
    /// Cloudflare and often 403s a plain client). The fallback is owned here in
    /// the calendar module, so any consumer — CLI, TUI, or a future quant
    /// backend — gets it for free from a single method call.
    pub async fn fetch_with_fallback(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<CalendarFetch, String> {
        self.fetch_with_fallback_to(investing::ENDPOINT, wscn::ENDPOINT, start, end)
            .await
    }
}

/// Outcome of [`CalendarSource::fetch_with_fallback`]: the events plus which
/// provider actually served them and whether a fallback happened (so callers
/// can surface it without printing here).
#[derive(Debug)]
pub struct CalendarFetch {
    /// The fetched events, sorted chronologically.
    pub events: Vec<CalendarEvent>,
    /// The provider that actually served the data.
    pub served: CalendarSource,
    /// Whether the primary attempt failed and we fell back to the secondary.
    pub fell_back: bool,
}

impl CalendarSource {
    /// Like [`CalendarSource::fetch_with_fallback`] but with overridable
    /// endpoints, so the fallback chain can be exercised against mock servers.
    pub async fn fetch_with_fallback_to(
        &self,
        investing_endpoint: &str,
        wscn_endpoint: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<CalendarFetch, String> {
        let client = crate::sources::http::shared_client();
        let try_one = |src: CalendarSource| {
            let client = &client;
            async move {
                match src {
                    CalendarSource::Investing => {
                        investing::fetch(client, investing_endpoint, start, end).await
                    }
                    CalendarSource::Wallstreetcn => {
                        wscn::fetch(client, wscn_endpoint, start, end).await
                    }
                }
            }
        };
        if *self == CalendarSource::Investing {
            match try_one(CalendarSource::Investing).await {
                Ok(events) => {
                    return Ok(CalendarFetch {
                        events,
                        served: CalendarSource::Investing,
                        fell_back: false,
                    });
                }
                Err(first) => match try_one(CalendarSource::Wallstreetcn).await {
                    Ok(events) => {
                        return Ok(CalendarFetch {
                            events,
                            served: CalendarSource::Wallstreetcn,
                            fell_back: true,
                        });
                    }
                    Err(second) => {
                        return Err(format!("investing: {first}; wallstreetcn: {second}"));
                    }
                },
            }
        }
        match try_one(*self).await {
            Ok(events) => Ok(CalendarFetch {
                events,
                served: *self,
                fell_back: false,
            }),
            Err(e) => Err(e.to_string()),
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
            .fetch_with_fallback_to(&inv.url_str("/i"), &wscn.url_str("/w"), start, end)
            .await
            .expect("fetch");
        assert!(!got.fell_back, "primary success must not fall back");
        assert_eq!(got.served, CalendarSource::Investing);
        assert_eq!(got.events.len(), 1);
        assert_eq!(got.events[0].source, "investing");
        wscn.verify_and_clear();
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
            .fetch_with_fallback_to(&inv.url_str("/i"), &wscn.url_str("/w"), start, end)
            .await
            .expect("fallback should succeed");
        assert!(got.fell_back, "403 on primary must trigger fallback");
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
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(429).body("{}".to_string())),
        );
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();

        let err = CalendarSource::Investing
            .fetch_with_fallback_to(&inv.url_str("/i"), &wscn.url_str("/w"), start, end)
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
        let wscn = Server::run();
        wscn.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(429).body("{}".to_string())),
        );
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();

        let err = CalendarSource::Wallstreetcn
            .fetch_with_fallback_to(&wscn.url_str("/w"), &wscn.url_str("/w"), start, end)
            .await
            .expect_err("direct failure must not silently retry Investing");
        assert!(!err.contains("investing:"), "got: {err}");
    }
}
