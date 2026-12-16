//! Enrichment — one deep module behind "what should we compute for this item,
//! and what came back".
//!
//! Both `present()` (CLI) and `load_detail()` (TUI) used to repeat the same two
//! guards — only an English source is ever translated, and translating is what you
//! do *instead of* analysing unless the user asked for both — and then run the same
//! `translate → analyze` sequence with the same subtlety about which text feeds the
//! analysis. [`plan`] owns the decision and [`enrich`] owns the sequence; a caller
//! reports facts (its toggles, and what it already holds) and never re-derives the
//! policy. That is also why the TUI's detail pane takes a [`Plan`] instead of
//! working out its own loading state: the spinner and the background call cannot
//! disagree about whether a translation is coming.

use reqwest::Client;

use crate::cli_config::ModelConfig;
use crate::llm;

/// Which of the two LLM calls one item is worth making.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub translate: bool,
    pub analyze: bool,
}

impl Plan {
    pub fn is_noop(self) -> bool {
        !self.translate && !self.analyze
    }
}

/// Which halves the caller already holds, so [`plan`] can skip them.
///
/// A cache is the only reason this is an input: without it the same headline would
/// be re-translated every time the cursor passed over it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Have {
    pub translation: bool,
    pub analysis: bool,
}

/// Decide what to compute for one item.
///
/// - A Chinese source is never translated — there is nothing to translate.
/// - An English source is translated when analysis is off (so the user is not left
///   reading English), or when `force_translate` asks for both. `translate_on` in
///   the TUI is an independent opt-in.
/// - A half the caller already has is not asked for twice.
pub fn plan(is_english: bool, analyze_on: bool, force_translate: bool, have: Have) -> Plan {
    requested(is_english, analyze_on, !analyze_on || force_translate, have)
}

pub fn requested(is_english: bool, analyze_on: bool, translate_on: bool, have: Have) -> Plan {
    Plan {
        translate: is_english && translate_on && !have.translation,
        analyze: analyze_on && !have.analysis,
    }
}

/// What came back from [`enrich`].
#[derive(Debug, Default)]
pub struct Enrichment {
    /// `Some` whenever the plan asked for a translation — [`llm::translate`] falls
    /// back to the original text rather than failing, so there is always something
    /// to show.
    pub translation: Option<String>,
    /// `Some` only when the backend actually produced an analysis.
    pub analysis: Option<String>,
}

/// Run the plan for one news body.
///
/// `content` must already be scrubbed: it is what the prompt templates see, and a
/// leftover dateline or `【…】` block would be sent to the model and echoed back in
/// the answer. Every source produces it inside its own adapter, where the
/// [`ScrubSpec`](crate::scrub::ScrubSpec) is declared, so there is no call site
/// left that could pass an unscrubbed body.
pub async fn enrich(http: &Client, content: &str, plan: Plan, mc: &ModelConfig) -> Enrichment {
    let translation = if plan.translate {
        Some(llm::translate(http, content, &mc.translate_backend, &mc.translate_prompt).await)
    } else {
        None
    };
    // Analysis reads what would be spoken: the translation when there is one,
    // otherwise the original. Analysing untranslated English while a Chinese
    // translation is on screen would answer a question about different text.
    let spoke = translation.as_deref().unwrap_or(content);
    let analysis = if plan.analyze {
        llm::analyze(http, spoke, &mc.analysis_backend, &mc.analysis_prompt).await
    } else {
        None
    };
    Enrichment {
        translation,
        analysis,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTHING: Have = Have {
        translation: false,
        analysis: false,
    };

    #[test]
    fn a_chinese_source_is_never_translated() {
        assert!(!plan(false, false, true, NOTHING).translate);
        assert!(!plan(false, true, true, NOTHING).translate);
    }

    #[test]
    fn english_is_translated_instead_of_analysed_unless_both_are_asked_for() {
        assert_eq!(
            plan(true, false, false, NOTHING),
            Plan {
                translate: true,
                analyze: false
            }
        );
        assert_eq!(
            plan(true, true, false, NOTHING),
            Plan {
                translate: false,
                analyze: true
            },
            "with analysis on, the original is analysed rather than translated first"
        );
        assert_eq!(
            plan(true, true, true, NOTHING),
            Plan {
                translate: true,
                analyze: true
            }
        );
    }

    #[test]
    fn a_cached_half_is_not_paid_for_twice() {
        let have = Have {
            translation: true,
            analysis: true,
        };
        assert!(plan(true, true, true, have).is_noop());
        assert_eq!(
            plan(
                true,
                true,
                true,
                Have {
                    translation: true,
                    analysis: false
                }
            ),
            Plan {
                translate: false,
                analyze: true
            }
        );
    }
}

#[test]
fn both_tui_switches_off_mean_no_requests() {
    assert!(requested(true, false, false, Have::default()).is_noop());
}
