//! The calendar table: its events plus the cursor into them.
//!
//! Same shape as [`NewsList`](super::news_store::NewsList) over `TableState`,
//! with one difference that is a rule rather than a detail: a refresh *drops* the
//! selection. The list is newest-first and a row means "this event is upcoming",
//! so holding an index across a refresh would point at a different event and
//! silently mis-label whatever the user then reads.

use ratatui::widgets::TableState;

use adaq_news::calendar::{CalendarEvent, CalendarSource};

pub struct CalendarList {
    items: Vec<CalendarEvent>,
    state: TableState,
    /// The provider that actually served `items`, which differs from the one
    /// requested whenever the chain fell back.
    served: CalendarSource,
}

impl Default for CalendarList {
    fn default() -> Self {
        Self::new(CalendarSource::default())
    }
}

impl CalendarList {
    pub fn new(served: CalendarSource) -> Self {
        Self {
            items: Vec::new(),
            state: TableState::default(),
            served,
        }
    }

    pub fn items(&self) -> &[CalendarEvent] {
        &self.items
    }

    /// The cursor, for the renderer's read-only copy.
    pub fn state(&self) -> &TableState {
        &self.state
    }

    pub fn served(&self) -> CalendarSource {
        self.served
    }

    /// Replace the events with a fresh snapshot and clear the cursor, so the next
    /// `j` starts at the top of the new list rather than on an unrelated row.
    pub fn set_items(&mut self, items: Vec<CalendarEvent>, served: CalendarSource) {
        self.items = items;
        self.served = served;
        self.state.select(None);
    }

    /// Move the cursor by `delta`, clamped to the ends. An unselected table
    /// starts from the top.
    pub fn move_selected(&mut self, delta: i64) {
        if self.items.is_empty() {
            return;
        }
        let last = self.items.len() as i64 - 1;
        let cur = self.state.selected().unwrap_or(0) as i64;
        self.state
            .select(Some((cur + delta).clamp(0, last) as usize));
    }

    pub fn select_first(&mut self) {
        if !self.items.is_empty() {
            self.state.select(Some(0));
        }
    }

    pub fn select_last(&mut self) {
        if let Some(last) = self.items.len().checked_sub(1) {
            self.state.select(Some(last));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn events(n: usize) -> Vec<CalendarEvent> {
        (0..n)
            .map(|i| CalendarEvent {
                time: Utc.timestamp_opt(1_800_000_000 + i as i64, 0).unwrap(),
                country: "中国".into(),
                currency: "CNY".into(),
                importance: 3,
                title: format!("event {i}"),
                actual: None,
                forecast: None,
                previous: None,
                source: "wallstreetcn",
            })
            .collect()
    }

    #[test]
    fn a_refresh_drops_the_cursor_and_records_the_provider() {
        let mut list = CalendarList::new(CalendarSource::Investing);
        list.set_items(events(3), CalendarSource::Wallstreetcn);
        list.move_selected(2);
        assert_eq!(list.state().selected(), Some(2));

        list.set_items(events(3), CalendarSource::Investing);
        assert_eq!(list.state().selected(), None, "a stale row must not linger");
        assert_eq!(list.served(), CalendarSource::Investing);
    }

    #[test]
    fn an_unselected_table_starts_at_the_top() {
        let mut list = CalendarList::new(CalendarSource::Investing);
        list.set_items(events(3), CalendarSource::Investing);
        list.move_selected(1);
        assert_eq!(list.state().selected(), Some(1));
    }

    #[test]
    fn scrolling_clamps_and_ignores_an_empty_table() {
        let mut list = CalendarList::new(CalendarSource::Investing);
        list.move_selected(5);
        assert_eq!(list.state().selected(), None);

        list.set_items(events(2), CalendarSource::Investing);
        list.select_last();
        assert_eq!(list.state().selected(), Some(1));
        list.move_selected(5);
        assert_eq!(list.state().selected(), Some(1), "bottom does not wrap");
        list.select_first();
        assert_eq!(list.state().selected(), Some(0));
        list.move_selected(-5);
        assert_eq!(list.state().selected(), Some(0), "top does not wrap");
    }
}
