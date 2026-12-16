//! LLM concerns for the `adaq-news` binary: the resolved [`Backend`] type, the
//! prompt renderer, and the English→Chinese translation / stock-impact
//! analysis calls. Kept out of the `adaq_news` library (declared from `main.rs`,
//! not `lib.rs`) so the library stays a pure fetch layer, and grouped here so
//! the LLM boundary is one module rather than scattered between `translate.rs`
//! and `cli_config`'s config parsing.

use reqwest::Client;

/// The API compatibility a backend speaks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ApiCompatibility {
    /// The majority of configured gateways speak this one.
    #[default]
    OpenAI,
    Anthropic,
}

/// A fully-resolved model endpoint we can send a request to.
///
/// `Default` is the empty endpoint the tests point at a local mock; production
/// builds one from the resolved config.
#[derive(Clone, Debug, Default)]
pub struct Backend {
    pub compatibility: ApiCompatibility,
    pub url: String,
    pub model: String,
    pub api_key: String,
}

/// Default `max_tokens` for Anthropic requests (required by their API).
const ANTHROPIC_MAX_TOKENS: u32 = 1024;

/// Default OpenAI-compatible endpoint for a locally-running Ollama.
pub fn builtin_ollama() -> Backend {
    Backend {
        compatibility: ApiCompatibility::OpenAI,
        url: "http://localhost:11434/v1/chat/completions".to_string(),
        model: "kaelri/hy-mt2:1.8b".to_string(),
        api_key: String::new(),
    }
}

/// Default OpenAI-compatible endpoint for a locally-running LM Studio. The
/// model id must be set by the user in `[llm.lmstudio]` (it depends on
/// what they loaded); this placeholder is only used if they don't override it.
pub fn builtin_lmstudio() -> Backend {
    Backend {
        compatibility: ApiCompatibility::OpenAI,
        url: "http://localhost:1234/v1/chat/completions".to_string(),
        model: "lmstudio-model".to_string(),
        api_key: String::new(),
    }
}

/// Substitute `{text}` in a template with `body`; if the template has no
/// placeholder we just append the body so the news is never dropped.
pub fn render_prompt(template: &str, body: &str) -> String {
    if template.contains("{text}") {
        template.replace("{text}", body)
    } else {
        format!("{template}{body}")
    }
}

/// Default `max_tokens` for Anthropic requests (required by their API).
pub const fn anthropic_max_tokens() -> u32 {
    ANTHROPIC_MAX_TOKENS
}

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

/// Probe whether `backend` answers a minimal chat request. Returns `true` only
/// when the model actually produced a non-empty reply; `false` for unreachable
/// endpoints, rejected requests, or empty responses. Used by the TUI to detect
/// a misconfigured/unavailable model so it can warn and disable analysis.
pub async fn available(client: &Client, backend: &Backend) -> bool {
    generate(client, backend, "ping").await.is_some()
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
        ApiCompatibility::OpenAI => openai_chat(client, backend, prompt).await,
        ApiCompatibility::Anthropic => anthropic_messages(client, backend, prompt).await,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_prompt_substitutes_or_appends() {
        assert_eq!(render_prompt("翻译：{text}", "hello"), "翻译：hello");
        // No placeholder: the body is appended so the news is never dropped.
        assert_eq!(render_prompt("分析：", "news body"), "分析：news body");
    }

    #[test]
    fn builtin_backends_speak_openai() {
        assert_eq!(builtin_ollama().compatibility, ApiCompatibility::OpenAI);
        assert_eq!(builtin_lmstudio().compatibility, ApiCompatibility::OpenAI);
    }
}
