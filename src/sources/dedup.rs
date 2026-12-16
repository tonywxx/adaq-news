//! Cursor dedup shared by every timestamp-cursor source.
//!
//! Timestamp feeds resume at the newest second, excluding IDs already seen
//! there. Eastmoney uses its own MaxID pagination.

use crate::model::{Cursor, FetchResult, NewsItem};

/// Keep unseen boundary items and newer items, and return the cursor to resume
/// from next time.
///
/// An item with no parseable timestamp cannot be placed against the cursor, so
/// it is dropped rather than risked as a duplicate. When nothing was newer the
/// incoming cursor comes back unchanged, so a source is never told to resume
/// from a position it did not reach.
pub fn keep_newer(items: Vec<NewsItem>, since: &Cursor) -> FetchResult {
    let bound = since.unix_seconds();
    // Legacy numeric cursors exclude the whole second. New tokens remember its IDs.
    let mut ids = since.token().split_once(':').and_then(|(_, json)| {
        serde_json::from_str::<std::collections::BTreeSet<String>>(json).ok()
    });
    let mut out = Vec::new();
    let mut batch = std::collections::HashSet::new();
    for mut item in items {
        let Some(ts) = item.timestamp.map(|t| t.timestamp()) else {
            continue;
        };
        if item.id.trim().is_empty() {
            item.id = format!("{ts}:{}", item.content);
        }
        if bound.is_some_and(|b| {
            ts < b || (ts == b && ids.as_ref().is_none_or(|seen| seen.contains(&item.id)))
        }) {
            continue;
        }
        if batch.insert((ts, item.id.clone())) {
            out.push(item);
        }
    }
    let next_cursor = if let Some(ts) = out
        .iter()
        .filter_map(|it| it.timestamp)
        .max()
        .map(|t| t.timestamp())
    {
        if Some(ts) != bound {
            ids = None;
        }
        let seen = ids.get_or_insert_default();
        seen.extend(
            out.iter()
                .filter(|it| it.timestamp.is_some_and(|t| t.timestamp() == ts))
                .map(|it| it.id.clone()),
        );
        Cursor::Resume(format!("{ts}:{}", serde_json::to_string(seen).unwrap()))
    } else {
        since.clone()
    };
    FetchResult {
        items: out,
        next_cursor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn item(id: &str, ts: Option<i64>) -> NewsItem {
        NewsItem {
            id: id.into(),
            source: "test",
            content: "hello".into(),
            title: None,
            timestamp: ts.map(|s| Utc.timestamp_opt(s, 0).unwrap()),
            url: None,
        }
    }

    #[test]
    fn same_second_arrival_only_emitted_once() {
        let a = keep_newer(vec![item("a", Some(10))], &Cursor::Latest);
        let batch = vec![
            item("a", Some(10)),
            item("b", Some(10)),
            item("b", Some(10)),
        ];
        let b = keep_newer(batch.clone(), &a.next_cursor);
        assert_eq!(b.items.len(), 1);
        assert_eq!(b.items[0].id, "b");
        assert!(keep_newer(batch, &b.next_cursor).items.is_empty());
    }
    #[test]
    fn keeps_only_strictly_newer() {
        let fr = keep_newer(
            vec![
                item("old", Some(100)),
                item("same", Some(200)),
                item("new", Some(300)),
            ],
            &Cursor::Resume("200".into()),
        );
        assert_eq!(fr.items.len(), 1);
        assert_eq!(fr.items[0].id, "new");
        assert_eq!(fr.next_cursor.unix_seconds(), Some(300));
    }

    #[test]
    fn latest_has_no_bound_so_everything_survives() {
        let fr = keep_newer(
            vec![item("a", Some(100)), item("b", Some(300))],
            &Cursor::Latest,
        );
        assert_eq!(fr.items.len(), 2);
        assert_eq!(fr.next_cursor.unix_seconds(), Some(300));
    }

    #[test]
    fn drops_items_without_timestamp() {
        let fr = keep_newer(vec![item("no-ts", None)], &Cursor::Latest);
        assert!(fr.items.is_empty());
    }

    #[test]
    fn nothing_newer_keeps_the_incoming_cursor() {
        let since = Cursor::Resume("200".into());
        let fr = keep_newer(vec![item("old", Some(50))], &since);
        assert!(fr.items.is_empty());
        assert_eq!(fr.next_cursor, since);

        // …including "no position yet", which must not become a bogus epoch bound.
        let fr = keep_newer(vec![item("undated", None)], &Cursor::Latest);
        assert_eq!(fr.next_cursor, Cursor::Latest);
    }

    #[test]
    fn an_unparseable_token_is_no_bound() {
        let fr = keep_newer(vec![item("a", Some(100))], &Cursor::Resume("MaxID".into()));
        assert!(matches!(fr.next_cursor, Cursor::Resume(_)));
        assert_eq!(fr.items.len(), 1);
    }
}
