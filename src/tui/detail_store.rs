//! The detail pane's state machine: what is showing for the selected item, what
//! is still loading, and what has already been paid for.
//!
//! Three rules live here, and all three used to be spread across the refresh
//! handler, the key handler, and the completion callback:
//!
//! 1. A result is only shown if it belongs to the item under the cursor — the
//!    user may have moved on while the LLM was thinking.
//! 2. Work already in the per-item cache is never re-run, so a refresh that
//!    re-selects the same headline doesn't re-translate it.
//! 3. Which panes to compute depends on the toggles *and* the cache, and is
//!    decided once, here, rather than at each call site.

use std::collections::HashMap;

use crate::enrichment::Plan;

/// Translation/analysis already computed for one news item, kept across
/// refreshes so an LLM call is never paid for twice.
#[derive(Clone, Default)]
pub struct CachedDetail {
    pub translation: Option<String>,
    pub analysis: Option<String>,
}

/// What the detail pane shows for the currently selected item.
#[derive(Default)]
pub struct Detail {
    /// The item these fields belong to. `None` = nothing selected. A result
    /// arriving for any other id is stale and gets dropped.
    pub item_id: Option<String>,
    pub translation: Option<String>,
    pub analysis: Option<String>,
    pub loading_translation: bool,
    pub loading_analysis: bool,
}

impl Detail {
    pub fn empty() -> Self {
        Self::default()
    }

    /// The text to read aloud for the item this pane describes: the analysis
    /// when analysis is on and present, else the translation when that is on and
    /// present, else the item's own content.
    pub fn spoke(
        &self,
        item_content: &str,
        analysis_on: bool,
        translate_on: bool,
        is_english: bool,
    ) -> String {
        if analysis_on && let Some(analysis) = &self.analysis {
            return analysis.clone();
        }
        if translate_on
            && is_english
            && let Some(translation) = &self.translation
        {
            return translation.clone();
        }
        item_content.to_string()
    }

    /// Start showing a different item.
    ///
    /// `plan` says what the caller is going to compute — deciding that is
    /// [`enrichment::plan`]'s job, not this pane's, so the two cannot disagree
    /// about whether a translation is coming. The cached halves appear at once,
    /// and only for a pane the toggles keep visible; everything else is marked
    /// loading, which is what the spinner reads.
    pub fn begin(
        &mut self,
        item_id: &str,
        cached: Option<&CachedDetail>,
        show_translation: bool,
        show_analysis: bool,
        plan: Plan,
    ) {
        self.item_id = Some(item_id.to_string());
        self.translation = if show_translation {
            cached.and_then(|c| c.translation.clone())
        } else {
            None
        };
        self.analysis = if show_analysis {
            cached.and_then(|c| c.analysis.clone())
        } else {
            None
        };
        self.loading_translation = plan.translate;
        self.loading_analysis = plan.analyze;
    }

    pub fn clear(&mut self) {
        *self = Detail::empty();
    }

    /// Record a finished result. Returns whether it was *shown* — `false` means
    /// the cursor moved on and the caller should not, e.g., auto-read it.
    pub fn complete(
        &mut self,
        item_id: &str,
        translation: Option<String>,
        analysis: Option<String>,
    ) -> bool {
        if self.item_id.as_deref() != Some(item_id) {
            return false;
        }
        if self.loading_translation {
            self.translation = translation;
        }
        if self.loading_analysis {
            self.analysis = analysis;
        }
        self.loading_translation = false;
        self.loading_analysis = false;
        true
    }
}

/// The per-item cache plus the pane, so "have we already paid for this?" and
/// "what is on screen?" are answered by one owner.
#[derive(Default)]
pub struct DetailStore {
    pub detail: Detail,
    cache: HashMap<String, CachedDetail>,
}

impl DetailStore {
    pub fn retain(&mut self, items: &[adaq_news::model::NewsItem]) {
        let keys: std::collections::HashSet<_> = items.iter().map(super::item_key).collect();
        self.cache.retain(|k, _| keys.contains(k));
    }
    pub fn cached(&self, item_id: &str) -> Option<&CachedDetail> {
        self.cache.get(item_id)
    }

    /// Cache a finished result *and* show it if the pane still describes that
    /// item. The cache is always written, because an in-flight result is worth
    /// keeping even when the user has navigated away. Returns whether it was
    /// shown.
    pub fn cache_and_show(
        &mut self,
        item_id: &str,
        translation: Option<String>,
        analysis: Option<String>,
    ) -> bool {
        let shown = self
            .detail
            .complete(item_id, translation.clone(), analysis.clone());
        if translation.is_some() || analysis.is_some() {
            let entry = self.cache.entry(item_id.to_string()).or_default();
            if let Some(tr) = translation {
                entry.translation = Some(tr);
            }
            if let Some(an) = analysis {
                entry.analysis = Some(an);
            }
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cached_result_appears_at_once_with_nothing_loading() {
        let mut store = DetailStore::default();
        store.cache.insert(
            "a".into(),
            CachedDetail {
                translation: Some("译".into()),
                analysis: Some("析".into()),
            },
        );
        let cached = store.cached("a").cloned();
        // `plan` asked for nothing because both halves were already cached.
        store
            .detail
            .begin("a", cached.as_ref(), true, true, Plan::default());
        assert_eq!(store.detail.translation.as_deref(), Some("译"));
        assert_eq!(store.detail.analysis.as_deref(), Some("析"));
        assert!(!store.detail.loading_translation && !store.detail.loading_analysis);
    }

    #[test]
    fn a_half_the_plan_asked_for_shows_as_loading() {
        let mut store = DetailStore::default();
        store.cache.insert(
            "a".into(),
            CachedDetail {
                translation: Some("译".into()),
                analysis: None,
            },
        );
        let cached = store.cached("a").cloned();
        store.detail.begin(
            "a",
            cached.as_ref(),
            true,
            true,
            Plan {
                translate: false,
                analyze: true,
            },
        );
        assert_eq!(store.detail.translation.as_deref(), Some("译"));
        assert!(store.detail.loading_analysis);
        assert!(!store.detail.loading_translation);
    }

    #[test]
    fn a_pane_the_toggles_hide_stays_empty_even_when_cached() {
        let mut store = DetailStore::default();
        store.cache.insert(
            "a".into(),
            CachedDetail {
                translation: Some("译".into()),
                analysis: Some("析".into()),
            },
        );
        let cached = store.cached("a").cloned();
        // Analysis off, and an English source whose translation pane is off: the
        // cached text must not leak back onto screen.
        store
            .detail
            .begin("a", cached.as_ref(), false, false, Plan::default());
        assert_eq!(store.detail.translation, None);
        assert_eq!(store.detail.analysis, None);

        // A Chinese source has no translation pane at all, whatever the toggle says.
        store.detail.begin(
            "a",
            cached.as_ref(),
            false,
            true,
            Plan {
                translate: false,
                analyze: true,
            },
        );
        assert_eq!(store.detail.translation, None);
        assert_eq!(store.detail.analysis.as_deref(), Some("析"));
    }

    #[test]
    fn a_result_for_a_different_item_is_cached_but_not_shown() {
        let mut store = DetailStore::default();
        store.detail.begin("b", None, true, true, Plan::default());
        let shown = store.cache_and_show("a", Some("译".into()), Some("析".into()));
        assert!(!shown, "the cursor moved on; the pane must not jump");
        assert_eq!(store.detail.translation, None);
        assert_eq!(
            store.cached("a").unwrap().translation.as_deref(),
            Some("译"),
            "the work is still worth keeping"
        );
    }

    #[test]
    fn spoken_text_prefers_analysis_then_translation_then_content() {
        let mut detail = Detail::empty();
        detail.begin("a", None, true, true, Plan::default());
        assert_eq!(detail.spoke("原文", true, true, false), "原文");
        detail.analysis = Some("分析".into());
        assert_eq!(detail.spoke("原文", true, true, false), "分析");
        assert_eq!(
            detail.spoke("原文", false, true, true),
            "原文",
            "analysis switched off means the analysis on screen is not read"
        );
        detail.translation = Some("译文".into());
        assert_eq!(detail.spoke("原文", false, true, true), "译文");
    }

    #[test]
    fn failed_analysis_stops_loading() {
        let mut detail = Detail::empty();
        detail.begin(
            "a",
            None,
            false,
            true,
            Plan {
                translate: false,
                analyze: true,
            },
        );
        assert!(detail.complete("a", None, None));
        assert!(!detail.loading_analysis);
    }
    #[test]
    fn selecting_nothing_clears_the_pane() {
        let mut detail = Detail::empty();
        detail.begin("a", None, true, true, Plan::default());
        detail.clear();
        assert_eq!(detail.item_id, None);
        assert!(!detail.loading_translation && !detail.loading_analysis);
    }
}
