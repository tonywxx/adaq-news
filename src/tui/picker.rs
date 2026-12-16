//! The data-source picker: one popup's whole state machine.
//!
//! `f` opens a working copy of the current selection — news sources are
//! multi-select, the calendar is single-select — Enter applies it and closes,
//! Esc discards it. Four loose `App` fields and three methods spread across the
//! key handler used to express that; it lives here now, including the ordered
//! list it renders, so the popup can be driven and asserted without a terminal.

use std::collections::HashSet;

use adaq_news::CalendarSource;
use adaq_news::sources::registry::all_source_specs;
use ratatui::widgets::ListState;

/// A single selectable entry in the data-source picker.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickerItem {
    News(&'static str),
    Calendar(CalendarSource),
}

/// The picker list: every news source (multi-select), then the calendar
/// providers (single-select). Order follows the registry's display order, so the
/// popup and the news list agree without either saying so.
pub fn items() -> Vec<PickerItem> {
    let mut items: Vec<PickerItem> = all_source_specs()
        .iter()
        .map(|s| PickerItem::News(s.id))
        .collect();
    items.extend(
        CalendarSource::CHAIN
            .iter()
            .copied()
            .map(PickerItem::Calendar),
    );
    items
}

pub struct PickerState {
    open: bool,
    state: ListState,
    news_sel: HashSet<&'static str>,
    cal_sel: CalendarSource,
}

impl Default for PickerState {
    fn default() -> Self {
        Self::new()
    }
}

impl PickerState {
    pub fn new() -> Self {
        Self {
            open: false,
            state: ListState::default(),
            news_sel: HashSet::new(),
            cal_sel: CalendarSource::default(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The cursor, for the renderer's read-only copy.
    pub fn state(&self) -> &ListState {
        &self.state
    }

    pub fn is_selected(&self, id: &'static str) -> bool {
        self.news_sel.contains(&id)
    }

    pub fn calendar_sel(&self) -> CalendarSource {
        self.cal_sel
    }

    /// Open a working copy of the live selection, cursor at the top.
    pub fn open(&mut self, news: &[&'static str], calendar: CalendarSource) {
        self.news_sel = news.iter().copied().collect();
        self.cal_sel = calendar;
        self.state.select(Some(0));
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Toggle the row under the cursor: news is multi-select, calendar is a radio.
    pub fn toggle(&mut self) {
        match items().get(self.state.selected().unwrap_or(0)).copied() {
            Some(PickerItem::News(id)) => {
                if !self.news_sel.remove(&id) {
                    self.news_sel.insert(id);
                }
            }
            Some(PickerItem::Calendar(c)) => self.cal_sel = c,
            None => {}
        }
    }

    /// Move the cursor by `delta`, clamped to the ends — the same rule the news
    /// and calendar lists use, so no popup can wrap to the top by accident.
    pub fn move_cursor(&mut self, delta: i64) {
        let len = items().len();
        if len == 0 {
            return;
        }
        let cur = self.state.selected().unwrap_or(0) as i64;
        self.state
            .select(Some((cur + delta).clamp(0, len as i64 - 1) as usize));
    }

    pub fn select_first(&mut self) {
        if !items().is_empty() {
            self.state.select(Some(0));
        }
    }

    pub fn select_last(&mut self) {
        if let Some(last) = items().len().checked_sub(1) {
            self.state.select(Some(last));
        }
    }

    /// The applied selection, in registry order (which is how the caller displays
    /// it), plus the calendar provider.
    pub fn news_selection(&self) -> Vec<&'static str> {
        all_source_specs()
            .iter()
            .filter(|s| self.news_sel.contains(&s.id))
            .map(|s| s.id)
            .collect()
    }

    /// Accept the working copy: what the caller should switch to.
    pub fn apply(&mut self) -> (Vec<&'static str>, CalendarSource) {
        self.open = false;
        (self.news_selection(), self.cal_sel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_every_news_source_then_the_calendar_chain() {
        let list = items();
        let news = all_source_specs().len();
        assert_eq!(list.len(), news + CalendarSource::CHAIN.len());
        assert!(matches!(list[0], PickerItem::News(_)));
        assert!(matches!(list[news], PickerItem::Calendar(_)));
    }

    #[test]
    fn opening_seeds_from_the_live_selection() {
        let mut p = PickerState::new();
        p.open(&["sina", "jin10"], CalendarSource::Wallstreetcn);
        assert!(p.is_open());
        assert!(p.is_selected("sina"));
        assert!(!p.is_selected("eastmoney"));
        assert_eq!(p.calendar_sel(), CalendarSource::Wallstreetcn);
        assert_eq!(p.state().selected(), Some(0));
    }

    /// Walk the cursor to the row naming `want`. `move_cursor` is relative, so
    /// step from where it is rather than assuming the absolute index is a delta.
    fn go_to(p: &mut PickerState, want: PickerItem) {
        let target = items().iter().position(|i| *i == want).expect("row");
        let cur = p.state().selected().unwrap_or(0);
        p.move_cursor(target as i64 - cur as i64);
        assert_eq!(p.state().selected(), Some(target), "cursor did not land");
    }

    #[test]
    fn news_rows_toggle_and_calendar_rows_are_a_radio() {
        let mut p = PickerState::new();
        p.open(&["sina"], CalendarSource::Investing);

        go_to(&mut p, PickerItem::News("sina"));
        p.toggle(); // the row under the cursor was on, so it goes off
        assert!(!p.is_selected("sina"));
        p.toggle(); // and back on
        assert!(p.is_selected("sina"));

        go_to(&mut p, PickerItem::Calendar(CalendarSource::Wallstreetcn));
        p.toggle();
        assert_eq!(p.calendar_sel(), CalendarSource::Wallstreetcn);
        go_to(&mut p, PickerItem::Calendar(CalendarSource::Investing));
        p.toggle();
        assert_eq!(
            p.calendar_sel(),
            CalendarSource::Investing,
            "picking the other provider deselects the first"
        );
    }

    #[test]
    fn apply_returns_registry_order_and_closes() {
        let mut p = PickerState::new();
        p.open(&["10jqka", "eastmoney", "sina"], CalendarSource::Investing);
        let (news, cal) = p.apply();
        assert!(!p.is_open());
        assert_eq!(
            news,
            vec!["eastmoney", "sina", "10jqka"],
            "display order, not selection order"
        );
        assert_eq!(cal, CalendarSource::Investing);
    }

    #[test]
    fn the_cursor_clamps_at_both_ends() {
        let mut p = PickerState::new();
        p.open(&[], CalendarSource::Investing);
        p.move_cursor(-9);
        assert_eq!(p.state().selected(), Some(0));
        p.move_cursor(9999);
        assert_eq!(p.state().selected(), Some(items().len() - 1));
        p.select_first();
        assert_eq!(p.state().selected(), Some(0));
        p.select_last();
        assert_eq!(p.state().selected(), Some(items().len() - 1));
    }
}
