//! The fetch seam — one deep module behind "GET a feed and hand back its payload".
//!
//! Every source used to repeat the same three decisions — which headers to send,
//! what a non-200 means, and whether the body is the feed or an anti-bot page —
//! and they reached different answers ([`crate::sources::rss`] retried 429 while
//! [`crate::calendar`] reported it as a plain status, and half the sources
//! ignored status outright). They live here now: a source declares only the
//! *shape* of payload it expects and keeps its own parsing difference.

use std::time::Duration;

use reqwest::Client;
use reqwest::header::{ACCEPT, REFERER, RETRY_AFTER, USER_AGENT};

use crate::error::NewsError;
use crate::util::looks_like_json;

/// Browser-like UA. The Chinese flash feeds and Cloudflare-fronted English ones
/// answer with JSON to this and with an interstitial to anything else.
pub const CHROME_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

/// UA for endpoints that answer us as we are.
pub const LIBRARY_UA: &str = "adaq-news/0.1";

/// Accept header for the JSON flash feeds.
pub const ACCEPT_JSON: &str = "application/json, text/plain, */*";

/// A feed answers inside this or we treat the poll as failed; the poller backs
/// off and tries again on the next tick.
const FEED_TIMEOUT: Duration = Duration::from_secs(20);

/// An LLM completion for a whole news item takes far longer than a feed read,
/// so it gets its own client rather than inheriting the feed timeout.
const LLM_TIMEOUT: Duration = Duration::from_secs(120);

/// Client for reading feeds: pooled connections, bounded request timeout.
pub fn feed_client() -> Client {
    client_with(LIBRARY_UA, FEED_TIMEOUT)
}

/// Client for LLM calls. Still bounded — an un-timed-out request inside the TUI
/// render loop freezes the terminal.
pub fn llm_client() -> Client {
    client_with(LIBRARY_UA, LLM_TIMEOUT)
}

fn client_with(ua: &str, timeout: Duration) -> Client {
    Client::builder()
        .user_agent(ua)
        .timeout(timeout)
        .build()
        .expect("reqwest client builds")
}

/// The shape of payload a feed is expected to return.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    /// A bare JSON document.
    Json,
    /// XML / RSS.
    Xml,
    /// An HTML page (screen-scraping adapters).
    Html,
    /// JSON behind a JS assignment, e.g. `var ajaxResult={…};`.
    PrefixedJson(&'static str),
    /// The outermost balanced JSON array inside a JS blob, e.g. `var newest = […];`.
    JsonArray,
}

impl BodyKind {
    /// Cut `body` down to the payload, or `None` when it is not this shape.
    ///
    /// `None` is how an anti-bot interstitial is recognised: it arrives with a
    /// 200 from some endpoints and a 403 from others, so the shape, not the
    /// status code, is what actually distinguishes it.
    pub fn payload(self, body: &str) -> Option<&str> {
        match self {
            Self::Json => looks_like_json(body).then_some(body),
            // An XML document opens with a declaration or a root tag; an
            // interstitial does not. Deeper well-formedness is the parser's call.
            Self::Xml => body.trim_start().starts_with('<').then_some(body),
            Self::Html => Some(body),
            Self::PrefixedJson(prefix) => {
                let rest = body.trim().strip_prefix(prefix).unwrap_or(body).trim();
                let rest = rest.trim_end_matches(';').trim();
                looks_like_json(rest).then_some(rest)
            }
            Self::JsonArray => balanced_array(body),
        }
    }

    /// Parse the JSON this feed promised out of a raw response body, or say why
    /// it is not that. The shape check and the serde parse are one step because
    /// a block page must not surface as a parse error.
    pub fn parse_json(self, body: &str) -> Result<serde_json::Value, NewsError> {
        let payload = self.payload(body).ok_or(NewsError::UnparseableBody)?;
        Ok(serde_json::from_str(payload)?)
    }
}

/// The outermost balanced `[...]` in `body`, ignoring a JS wrapper before it and
/// any trailing characters after it.
fn balanced_array(body: &str) -> Option<&str> {
    let start = body.find('[')?;
    let mut depth = 0usize;
    for (i, c) in body[start..].char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&body[start..start + i + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

/// One feed request. Built by the caller, consumed by [`get`] — the transport
/// dependency comes in rather than being created here.
pub struct Request<'a> {
    pub client: &'a Client,
    pub url: &'a str,
    /// Failing-source label for [`NewsError::Http`].
    pub source_id: &'a str,
    pub ua: &'static str,
    pub referer: Option<&'a str>,
    pub accept: Option<&'static str>,
    pub kind: BodyKind,
}

/// GET `req` and return the raw response body.
///
/// The whole upstream-status policy sits behind this one call:
/// 429/503 become [`NewsError::RateLimited`] carrying `Retry-After` (checked
/// first — Cloudflare serves its throttle as a plain-text body, which would
/// otherwise be misread as an unparseable feed); a body that is not the expected
/// shape becomes [`NewsError::UnparseableBody`] whatever status it came with;
/// any other non-success becomes [`NewsError::UpstreamStatus`].
pub async fn get(req: Request<'_>) -> Result<String, NewsError> {
    let mut request = req.client.get(req.url).header(USER_AGENT, req.ua);
    if let Some(referer) = req.referer {
        request = request.header(REFERER, referer);
    }
    if let Some(accept) = req.accept {
        request = request.header(ACCEPT, accept);
    }

    let http = |e: reqwest::Error| NewsError::Http(req.source_id.to_string(), e.to_string());
    let response = request.send().await.map_err(http)?;
    let status = response.status();
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let body = response.text().await.map_err(http)?;

    if matches!(status.as_u16(), 429 | 503) {
        return Err(NewsError::RateLimited(retry_after));
    }
    match (status.is_success(), req.kind.payload(&body)) {
        (true, Some(_)) => Ok(body),
        (_, None) => Err(NewsError::UnparseableBody),
        (false, Some(_)) => Err(NewsError::UpstreamStatus(status.as_u16())),
    }
}

/// Retry `fetch` while the upstream keeps rate-limiting us, backing off by its
/// `Retry-After` hint (or `floor` when it omits one) between `attempts` retries.
///
/// Any other error is returned immediately — retrying a 404 helps nobody — and so
/// is the final rate-limit, which lets the caller decide whether to fall back,
/// back off for the tick, or give up.
pub async fn retry_on_rate_limit<T, B, F, Fut>(
    attempts: u32,
    backoff: B,
    mut fetch: F,
) -> Result<T, NewsError>
where
    B: Fn(Option<u64>) -> Duration,
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, NewsError>>,
{
    let mut retried = 0;
    loop {
        match fetch().await {
            Ok(value) => return Ok(value),
            Err(NewsError::RateLimited(after)) if retried < attempts => {
                let wait = backoff(after);
                retried += 1;
                tokio::time::sleep(wait).await;
            }
            Err(e) => return Err(e),
        }
    }
}

/// A [`retry_on_rate_limit`] backoff that honours the server's `Retry-After` but
/// never waits longer than `cap`, falling back to `floor` when it sent no hint.
///
/// For a caller in the foreground, where the reason the request failed is usually
/// that something else is reachable right now.
pub fn capped_backoff(floor: Duration, cap: Duration) -> impl Fn(Option<u64>) -> Duration {
    move |after| after.map(Duration::from_secs).unwrap_or(floor).min(cap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    async fn counts_attempts(
        failures: u32,
        error: fn() -> NewsError,
    ) -> (Result<&'static str, NewsError>, Rc<Cell<u32>>) {
        let calls = Rc::new(Cell::new(0));
        let result = {
            let calls = calls.clone();
            retry_on_rate_limit(
                3,
                |_| Duration::from_millis(0),
                move || {
                    let calls = calls.clone();
                    async move {
                        let n = calls.get() + 1;
                        calls.set(n);
                        if n <= failures {
                            Err(error())
                        } else {
                            Ok("ok")
                        }
                    }
                },
            )
            .await
        };
        (result, calls)
    }

    #[tokio::test]
    async fn retries_only_rate_limits() {
        let (res, calls) = counts_attempts(0, || NewsError::RateLimited(Some(0))).await;
        assert!(res.is_ok());
        assert_eq!(calls.get(), 1, "a success is not retried");

        let (res, calls) = counts_attempts(2, || NewsError::RateLimited(Some(0))).await;
        assert!(res.is_ok());
        assert_eq!(calls.get(), 3, "two rate-limits then a success");

        let (res, calls) = counts_attempts(9, || NewsError::UpstreamStatus(500)).await;
        assert!(matches!(res, Err(NewsError::UpstreamStatus(500))));
        assert_eq!(calls.get(), 1, "a 500 must not be retried");

        // Exhausted retries surface the last rate-limit for the caller to act on.
        let (res, calls) = counts_attempts(9, || NewsError::RateLimited(Some(0))).await;
        assert!(matches!(res, Err(NewsError::RateLimited(_))));
        assert_eq!(calls.get(), 4, "initial attempt plus three retries");
    }

    #[test]
    fn payload_recognises_each_shape() {
        assert_eq!(BodyKind::Json.payload(r#"{"a":1}"#), Some(r#"{"a":1}"#));
        assert_eq!(BodyKind::Json.payload("<html>nope</html>"), None);
        assert_eq!(
            BodyKind::PrefixedJson("var ajaxResult=").payload("var ajaxResult={\"a\":1};"),
            Some(r#"{"a":1}"#)
        );
        // Prefix absent: the body is still bare JSON, so it passes through.
        assert_eq!(
            BodyKind::PrefixedJson("var ajaxResult=").payload(r#"{"a":1}"#),
            Some(r#"{"a":1}"#)
        );
        assert_eq!(
            BodyKind::JsonArray.payload("var newest = [1,[2],3];\n"),
            Some("[1,[2],3]")
        );
        assert_eq!(
            BodyKind::JsonArray.payload("var newest = {not:an,array}"),
            None
        );
        // A block page behind a JSONP wrapper is still not an array.
        assert_eq!(BodyKind::JsonArray.payload("<html>challenge</html>"), None);
    }

    #[test]
    fn parse_json_rejects_a_block_page_as_transient() {
        assert!(matches!(
            BodyKind::Json.parse_json("<html>blocked</html>"),
            Err(NewsError::UnparseableBody)
        ));
        assert!(BodyKind::Json.parse_json(r#"{"ok":true}"#).is_ok());
        // Well-formed JSON that is not JSON is still a serde failure, not a skip.
        assert!(matches!(
            BodyKind::Json.parse_json("{trailing,}"),
            Err(NewsError::Json(_))
        ));
    }

    #[tokio::test]
    async fn rate_limit_wins_over_body_shape() {
        use httptest::{Expectation, Server, matchers::*, responders::*};
        let server = Server::run();
        server.expect(
            Expectation::matching(any()).times(1).respond_with(
                status_code(429)
                    .insert_header("retry-after", "42")
                    .body("error code: 1015"),
            ),
        );
        let err = request(&server, BodyKind::Xml)
            .await
            .expect_err("429 must error");
        assert!(
            matches!(err, NewsError::RateLimited(Some(42))),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn block_page_with_a_success_status_is_transient() {
        use httptest::{Expectation, Server, matchers::*, responders::*};
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body("<html>challenge</html>")),
        );
        let err = request(&server, BodyKind::Json)
            .await
            .expect_err("block page must error");
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }

    #[tokio::test]
    async fn a_real_payload_with_an_error_status_reports_the_status() {
        use httptest::{Expectation, Server, matchers::*, responders::*};
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(500).body(r#"{"ok":true}"#)),
        );
        let err = request(&server, BodyKind::Json)
            .await
            .expect_err("500 must error");
        assert!(matches!(err, NewsError::UpstreamStatus(500)), "got {err:?}");
    }

    async fn request(server: &httptest::Server, kind: BodyKind) -> Result<String, NewsError> {
        get(Request {
            client: &feed_client(),
            url: &server.url_str("/feed"),
            source_id: "test",
            ua: LIBRARY_UA,
            referer: None,
            accept: None,
            kind,
        })
        .await
    }
}
