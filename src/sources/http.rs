//! Shared HTTP transport for the sources.
//!
//! Every source was hand-building the same GET: attach a UA (and often a
//! referer/accept), map a `reqwest::Error` into `NewsError::Http`, then pull the
//! body. `get_text` centralizes that plumbing. Each source keeps its own
//! *upstream-status policy* (rate-limit vs. unparseable) — that's the legitimate
//! seam difference — so the adapter returns the raw status, headers, and body.

use reqwest::Client;

use crate::error::NewsError;

/// Browser-like UA shared by the HTTP sources (used to dodge WAF/rate-limits).
pub const CHROME_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

/// A `reqwest::Client` configured like the poller's used to be: a UA and a
/// request timeout, shared across sources. Sources own one of these so the
/// transport stays out of the [`NewsSource`](crate::source::NewsSource)
/// interface.
pub fn shared_client() -> Client {
    Client::builder()
        .user_agent("adaq-news/0.1")
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .expect("reqwest client builds")
}

/// GET `url`, attaching the common UA plus any caller-supplied `referer`/`accept`.
/// Returns the raw status, headers, and body so each source can apply its own
/// upstream policy. The `reqwest::Error` → `NewsError::Http` mapping (with the
/// source id) is the one piece of boilerplate every source used to repeat.
pub async fn get_text(
    client: &Client,
    url: &str,
    source_id: &str,
    ua: &str,
    referer: Option<&str>,
    accept: Option<&str>,
) -> Result<(reqwest::StatusCode, reqwest::header::HeaderMap, String), NewsError> {
    let mut req = client.get(url).header(reqwest::header::USER_AGENT, ua);
    if let Some(r) = referer {
        req = req.header(reqwest::header::REFERER, r);
    }
    if let Some(a) = accept {
        req = req.header(reqwest::header::ACCEPT, a);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| NewsError::Http(source_id.into(), e))?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = resp
        .text()
        .await
        .map_err(|e| NewsError::Http(source_id.into(), e))?;
    Ok((status, headers, body))
}
