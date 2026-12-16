use super::*;
use adaq_news::sources::registry::{all_source_specs, sources_for_ids};
use serde_json::{Value, json};

fn news(item: &NewsItem, received: DateTime<Utc>) -> Value {
    json!({"id":item.id,"source":item.source,"title":item.title,"content":item.content,
        "url":item.url,"published_at":item.timestamp.map(|t|t.to_rfc3339()),"received_at":received.to_rfc3339()})
}
pub fn calendar(e: &CalendarEvent) -> Value {
    json!({"source":e.source,"time":e.time.to_rfc3339(),"country":e.country,"currency":e.currency,
        "title":e.title,"importance":e.importance,"actual":e.actual,"forecast":e.forecast,"previous":e.previous})
}
pub fn emit(format: OutputFormat, rows: impl Iterator<Item = Value>) {
    if format == OutputFormat::Json {
        println!("{}", Value::Array(rows.collect()));
    } else {
        for row in rows {
            println!("{row}");
        }
    }
}

pub async fn stream(mut poller: Poller, rc: &cli_config::RuntimeConfig) {
    if rc.mode == RunMode::Once {
        let rows = poller.poll_timed().await;
        if poller.health().all(|(_, h)| h.error.is_some()) {
            std::process::exit(1);
        }
        emit(rc.format, rows.iter().map(|(ts, item)| news(item, *ts)));
    } else {
        poller
            .run(|item| println!("{}", news(&item, Utc::now())))
            .await;
    }
}

pub async fn doctor(rc: &cli_config::RuntimeConfig, http: &Client) -> bool {
    let ids: Vec<_> = all_source_specs().iter().map(|spec| spec.id).collect();
    let feeds = sources_for_ids(&ids, Duration::from_secs(rc.interval));
    let checks = futures::future::join_all(feeds.into_iter().map(|(source, _)| async move {
        let start = std::time::Instant::now();
        let result = tokio::time::timeout(
            Duration::from_secs(30),
            source.fetch(&adaq_news::model::Cursor::Latest),
        )
        .await;
        let Ok(result) = result else {
            println!("{} TIMEOUT", source.id());
            return false;
        };
        let ms = start.elapsed().as_millis();
        match result {
            Ok(fr) => {
                let latest = fr.items.iter().filter_map(|it| it.timestamp).max();
                println!(
                    "{} {} {ms}ms rows={} latest={}",
                    source.id(),
                    if fr.items.is_empty() { "EMPTY" } else { "OK" },
                    fr.items.len(),
                    latest.map(|t| t.to_rfc3339()).unwrap_or_default()
                );
                !fr.items.is_empty()
            }
            Err(err) => {
                println!("{} FAIL {ms}ms {err}", source.id());
                false
            }
        }
    }));
    let mut ok = checks.await.into_iter().all(|v| v);
    let now = Utc::now();
    for cal in [CalendarSource::Investing, CalendarSource::Wallstreetcn] {
        let start = std::time::Instant::now();
        let result = cal
            .fetch(
                &fetch::feed_client(),
                now - ChronoDuration::days(1),
                now + ChronoDuration::days(1),
            )
            .await;
        let ms = start.elapsed().as_millis();
        match result {
            Ok(events) => {
                println!(
                    "{} {} {ms}ms rows={}",
                    cal.name(),
                    if events.is_empty() { "EMPTY" } else { "OK" },
                    events.len()
                );
                ok &= !events.is_empty();
            }
            Err(err) => {
                println!("{} FAIL {ms}ms {err}", cal.name());
                ok = false;
            }
        }
    }
    let m = &rc.model;
    for (name, b) in [
        ("translation", &m.translate_backend),
        ("analysis", &m.analysis_backend),
    ] {
        if name == "analysis"
            && b.compatibility == m.translate_backend.compatibility
            && b.url == m.translate_backend.url
            && b.model == m.translate_backend.model
            && b.api_key == m.translate_backend.api_key
        {
            continue;
        }
        let available = tokio::time::timeout(Duration::from_secs(30), llm::available(http, b))
            .await
            .unwrap_or(false);
        println!("LLM {name} {}", if available { "OK" } else { "FAIL" });
        ok &= available;
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_keeps_raw_content_and_both_times() {
        let t = DateTime::from_timestamp(100, 0).unwrap();
        let item = NewsItem {
            id: "1".into(),
            source: "a",
            content: "one\ntwo".into(),
            timestamp: Some(t),
            title: None,
            url: None,
        };
        let row = news(&item, t + ChronoDuration::seconds(2));
        assert_eq!(row["content"], item.content);
        assert_ne!(row["received_at"], row["published_at"]);
        assert_eq!(row.to_string().lines().count(), 1);
    }
}
