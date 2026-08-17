//! English→Chinese translation and stock-impact analysis via a configured LLM
//! backend. Both tasks share one `generate` path that branches on the backend's
//! API style (OpenAI- or Anthropic-compatible). Kept out of the `adaq_news`
//! library so the library stays a pure fetch layer.

use reqwest::Client;

use adaq_news::config::{Backend, anthropic_max_tokens, render_prompt};

/// Translate `text` to Simplified Chinese using `backend`. Never errors out: on
/// any failure the original `text` is returned unchanged. `prompt_tmpl` is a
/// template with a `{text}` placeholder for the news body.
pub async fn translate(
    client: &Client,
    text: &str,
    backend: &Backend,
    prompt_tmpl: &str,
) -> String {
    if text.trim().is_empty() {
        return text.to_string();
    }
    let prompt = render_prompt(prompt_tmpl, text);
    generate(client, backend, &prompt)
        .await
        .unwrap_or_else(|| text.to_string())
}

/// Analyze a news item for its stock-market impact, returning a concise Chinese
/// reply. Uses `backend`. `None` means "skip analysis" (backend unavailable or
/// empty response).
pub async fn analyze(
    client: &Client,
    text: &str,
    backend: &Backend,
    prompt_tmpl: &str,
) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    let prompt = render_prompt(prompt_tmpl, text);
    generate(client, backend, &prompt).await
}

/// Call the model behind `backend`. Branches on the API compatibility:
/// - OpenAI-compatible: `POST {url}` with `messages`, parse `choices[0].message.content`.
/// - Anthropic: `POST {url}` with `messages` + required `max_tokens`, parse `content[0].text`.
async fn generate(client: &Client, backend: &Backend, prompt: &str) -> Option<String> {
    match backend.compatibility {
        crate::config::ApiCompatibility::OpenAI => openai_chat(client, backend, prompt).await,
        crate::config::ApiCompatibility::Anthropic => {
            anthropic_messages(client, backend, prompt).await
        }
    }
}

async fn openai_chat(client: &Client, backend: &Backend, prompt: &str) -> Option<String> {
    let body = serde_json::json!({
        "model": backend.model,
        "messages": [{"role": "user", "content": prompt}],
        "stream": false,
    });
    let mut req = client.post(&backend.url).json(&body);
    if !backend.api_key.is_empty() {
        req = req.bearer_auth(&backend.api_key);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let value: serde_json::Value = resp.json().await.ok()?;
    value
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn anthropic_messages(client: &Client, backend: &Backend, prompt: &str) -> Option<String> {
    let body = serde_json::json!({
        "model": backend.model,
        "max_tokens": anthropic_max_tokens(),
        "messages": [{"role": "user", "content": prompt}],
    });
    let mut req = client
        .post(&backend.url)
        .json(&body)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json");
    if !backend.api_key.is_empty() {
        req = req.header("x-api-key", &backend.api_key);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let value: serde_json::Value = resp.json().await.ok()?;
    value
        .get("content")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("text"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}
