//! The news list: its items, the cursor into them, and the two rules that decide
//! which item is selected.
//!
//! Both rules used to be inline in the refresh handler — "keep the user's
//! selection across a refresh, but fall back to the newest item when there wasn't
//! one or the list shrank under it" — and in the scroll keys. They are the whole
//! behaviour of the list widget, so they live here where they can be asserted
//! without a terminal.

use ratatui::widgets::ListState;

use adaq_news::model::NewsItem;

pub struct NewsList {
    items: Vec<NewsItem>,
    state: ListState,
}

impl Default for NewsList {
    fn default() -> Self {
        Self::new()
    }
}

impl NewsList {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            state: ListState::default(),
        }
    }

    pub fn items(&self) -> &[NewsItem] {
        &self.items
    }

    /// The cursor, for the renderer. `ratatui` derives the scroll offset from
    /// `selected` on every frame, so it lays out a copy of this rather than being
    /// handed the app's own state — which is what lets `draw` take `&App`.
    pub fn state(&self) -> &ListState {
        &self.state
    }

    pub fn selected(&self) -> Option<usize> {
        self.state.selected()
    }

    pub fn selected_item(&self) -> Option<&NewsItem> {
        self.state.selected().and_then(|i| self.items.get(i))
    }

    /// Replace the list contents, keeping the cursor where the user left it.
    ///
    /// With nothing selected yet — the initial load — the cursor lands on `0`,
    /// which is the newest item because the caller sorts newest-first. A cursor
    /// past the end of a list that shrank is pulled back onto the last item
    /// rather than dropped.
    pub fn set_items(&mut self, items: Vec<NewsItem>) {
        let kept = match self.state.selected() {
            None if items.is_empty() => None,
            None => Some(0),
            Some(0) if !items.is_empty() => Some(0),
            Some(i) if !items.is_empty() => self
                .selected_item()
                .and_then(|old| {
                    items
                        .iter()
                        .position(|n| n.source == old.source && n.id == old.id)
                })
                .or(Some(i.min(items.len() - 1))),
            Some(_) => None,
        };
        self.items = items;
        self.state.select(kept);
    }

    /// Move the cursor by `delta`, clamped to the ends. Clamped, not wrapped:
    /// the list is newest-first and `j` at the bottom means "there is nothing
    /// further", so wrapping would teleport to the top.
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

    fn items(n: usize) -> Vec<NewsItem> {
        (0..n)
            .map(|i| NewsItem {
                id: i.to_string(),
                source: "test",
                content: format!("item {i}"),
                title: None,
                timestamp: None,
                url: None,
            })
            .collect()
    }

    #[test]
    fn first_load_selects_the_newest() {
        let mut list = NewsList::new();
        list.set_items(items(3));
        assert_eq!(list.selected(), Some(0));
        assert_eq!(list.selected_item().unwrap().id, "0");
    }

    #[test]
    fn a_refresh_keeps_the_cursor_on_the_same_row() {
        let mut list = NewsList::new();
        list.set_items(items(3));
        list.move_selected(2);
        assert_eq!(list.selected(), Some(2));
        list.set_items(items(3));
        assert_eq!(list.selected(), Some(2));
    }

    #[test]
    fn inserted_headline_does_not_move_a_reader_off_their_story() {
        let mut list = NewsList::new();
        list.set_items(items(3));
        list.move_selected(1);
        let mut updated = items(4);
        updated.rotate_right(1);
        list.set_items(updated);
        assert_eq!(list.selected_item().unwrap().id, "1");
        assert_eq!(list.selected(), Some(2));
    }
    #[test]
    fn a_shrinking_list_pulls_the_cursor_back() {
        let mut list = NewsList::new();
        list.set_items(items(5));
        list.select_last();
        assert_eq!(list.selected(), Some(4));
        list.set_items(items(2));
        assert_eq!(list.selected(), Some(1));
    }

    #[test]
    fn emptying_clears_the_cursor() {
        let mut list = NewsList::new();
        list.set_items(items(2));
        list.set_items(vec![]);
        assert_eq!(list.selected(), None);
        assert!(list.selected_item().is_none());
    }

    #[test]
    fn scrolling_clamps_at_the_ends() {
        let mut list = NewsList::new();
        list.set_items(items(3));
        list.move_selected(-5);
        assert_eq!(list.selected(), Some(0), "top does not wrap");
        list.move_selected(99);
        assert_eq!(list.selected(), Some(2), "bottom does not wrap");
        list.move_selected(1);
        assert_eq!(list.selected(), Some(2));
    }

    #[test]
    fn scrolling_an_empty_list_is_a_no_op() {
        let mut list = NewsList::new();
        list.move_selected(1);
        list.select_first();
        list.select_last();
        assert_eq!(list.selected(), None);
    }
}
