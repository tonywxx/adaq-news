use adaq_news::model::NewsItem;
use std::collections::VecDeque;

#[derive(Default)]
pub struct Recent(VecDeque<Headline>);
struct Headline {
    source: &'static str,
    ts: i64,
    text: String,
    id: String,
}

impl Recent {
    // Only collapse literal repeats across feeds. Keep punctuation, signs and numbers.
    pub fn accept(&mut self, item: &NewsItem) -> bool {
        self.duplicate_of(item).is_none()
    }
    pub fn duplicate_of(&mut self, item: &NewsItem) -> Option<String> {
        let time = item.timestamp?;
        let key = item
            .content
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(old) = self.0.iter().find(|old| {
            old.source != item.source && old.ts.abs_diff(time.timestamp()) <= 300 && old.text == key
        }) {
            return Some(format!("{}:{}", old.source, old.id));
        }
        if self.0.len() == 500 {
            self.0.pop_front();
        }
        self.0.push_back(Headline {
            source: item.source,
            ts: time.timestamp(),
            text: key,
            id: item.id.clone(),
        });
        None
    }
}

#[test]
fn cross_source_match_preserves_signs_and_times() {
    let mut recent = Recent::default();
    let mut item = NewsItem {
        source: "a",
        id: "1".into(),
        content: "CPI +1%".into(),
        timestamp: chrono::DateTime::from_timestamp(1, 0),
        title: None,
        url: None,
    };
    assert!(recent.accept(&item));
    item.source = "b";
    item.content = "CPI   +1%".into();
    assert!(!recent.accept(&item));
    item.content = "CPI -1%".into();
    assert!(recent.accept(&item));
    item.content = "CPI +1%".into();
    item.timestamp = chrono::DateTime::from_timestamp(302, 0);
    assert!(recent.accept(&item));
}
