//! Interactive ratatui terminal app: an economic-calendar tab and a news tab
//! with per-item translation/analysis and TTS, all adjustable at runtime.
//!
//! The event loop runs on a blocking thread (main is `#[tokio::main]`); every
//! network/LLM/speech action goes through the captured runtime handle, and slow
//! results are delivered back over a channel so the draw loop never blocks.

mod draw;
mod i18n;

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use adaq_news::model::NewsItem;
use adaq_news::sources::registry::{
    all_source_specs, ids_for_mode, is_english, sources_for_ids, tui_modes,
};
use adaq_news::{CalendarEvent, CalendarSource, Poller, RunMode};
use chrono::{Duration as ChronoDuration, Utc};
use crossterm::event::{self, Event, KeyCode, KeyEvent};
use ratatui::DefaultTerminal;
use ratatui::widgets::{ListState, TableState};
use reqwest::Client;
use tokio::runtime::Handle;

use crate::cli_config::RuntimeConfig;
use crate::llm;
use crate::{say, say_stop};

use i18n::{I18n, Lang};

/// How far back the news snapshot reaches (minutes). 24h gives a usable list
/// without flooding the UI.
const BACKFILL_MIN: u64 = 1440;
/// Cap on the number of news items kept in the list.
const MAX_NEWS: usize = 500;

/// A single selectable entry in the data-source picker. News sources are
/// multi-select (any number can be on at once); the calendar is single-select.
#[derive(Clone, Copy)]
enum PickerItem {
    News(&'static str),
    Calendar(CalendarSource),
}

/// Build the picker list: every news source (multi-select), then the two
/// calendar providers (single-select).
fn picker_items() -> Vec<PickerItem> {
    let mut items: Vec<PickerItem> = all_source_specs()
        .iter()
        .map(|s| PickerItem::News(s.id))
        .collect();
    items.push(PickerItem::Calendar(CalendarSource::Investing));
    items.push(PickerItem::Calendar(CalendarSource::Wallstreetcn));
    items
}

/// Results delivered from background tasks back to the event loop.
enum UiEvent {
    /// A detail load (translation + analysis) finished for a news item.
    DetailReady {
        item_id: String,
        translation: Option<String>,
        analysis: Option<String>,
    },
    /// A full data refresh (news + calendar) finished.
    Refreshed(RefreshResult),
    /// Progress while a refresh is in flight: which data source is currently
    /// being fetched (e.g. "获取 FinancialJuice 数据…"). Replaces the generic
    /// "Refreshing…" so the user can see where a slow refresh is stuck.
    Status(String),
    /// The LLM health check finished. `available=false` means the configured
    /// model is unusable, so analysis was disabled and a notice was shown.
    LlmCheck { available: bool },
}

struct RefreshResult {
    news: Vec<NewsItem>,
    news_error: Option<String>,
    calendar: Vec<CalendarEvent>,
    cal_served: CalendarSource,
    calendar_error: Option<String>,
    fell_back: bool,
}

/// The three tabs. `Home` is the dashboard (default); `News` and `Calendar`
/// are dedicated full-screen pages reached with Tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Home,
    News,
    Calendar,
}

impl Tab {
    fn next(self) -> Self {
        match self {
            Self::Home => Self::News,
            Self::News => Self::Calendar,
            Self::Calendar => Self::Home,
        }
    }

    /// Parse a `[tui].default_tab` string: `home` (default), `news`, or
    /// `calendar`. Returns `None` for unknown values so the caller can fall
    /// back to the built-in default.
    fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "home" => Some(Self::Home),
            "news" => Some(Self::News),
            "calendar" => Some(Self::Calendar),
            _ => None,
        }
    }
}

/// Per-selected-item LLM results.
#[derive(Default)]
struct Detail {
    item_id: Option<String>,
    translation: Option<String>,
    analysis: Option<String>,
    loading_translation: bool,
    loading_analysis: bool,
}

/// Cached translation/analysis for a news item, keyed by item id, so a refresh
/// that re-selects the same item doesn't re-run LLM work it already has.
#[derive(Clone, Default)]
struct CachedDetail {
    translation: Option<String>,
    analysis: Option<String>,
}

/// The whole TUI state. Held behind a `Mutex` so background tasks can update it
/// and the draw loop can read it.
struct App {
    rc: RuntimeConfig,
    /// Path to the config file, used to persist the data-source selection
    /// chosen in the `f` picker.
    config_path: String,
    lang: Lang,
    tab: Tab,
    help_open: bool,
    /// When on, a popup lets the user pick the news/calendar data source
    /// directly instead of cycling with `n` / `c`.
    picker_open: bool,
    /// Selection within the data-source picker popup.
    picker_state: ListState,
    /// Working multi-select set of news source ids while the picker is open.
    picker_news_sel: HashSet<&'static str>,
    /// Working single-select calendar source while the picker is open.
    picker_cal_sel: CalendarSource,
    // Runtime-adjustable settings (start from the resolved config).
    analysis_on: bool,
    translate_on: bool,
    speech_on: bool,
    /// When on, news + calendar are refreshed automatically every
    /// `rc.interval` seconds; when off, refresh is paused.
    live_on: bool,
    /// Set when a refresh completes and the selected (latest) item should be
    /// spoken automatically once its detail (analysis/translation) is ready.
    auto_speak: bool,
    /// Id of the item last considered for auto-speak, so unchanged refreshes
    /// don't re-read the same news.
    last_spoken_id: Option<String>,
    /// Preset the `n` key cycles through (only drives `news_sources`, not fetch).
    news_mode: RunMode,
    /// Selected news source ids (multi-select). Empty = no news fetched.
    news_sources: Vec<&'static str>,
    calendar_source: CalendarSource,
    /// Per-item cached translation/analysis, keyed by news item id.
    news_cache: HashMap<String, CachedDetail>,
    // Data.
    news: Vec<NewsItem>,
    news_state: ListState,
    news_error: Option<String>,
    calendar: Vec<CalendarEvent>,
    cal_state: TableState,
    /// The provider that actually served `calendar` (may differ after fallback).
    cal_served: CalendarSource,
    calendar_error: Option<String>,
    refreshing: bool,
    /// Per-source progress shown in the status bar while a refresh is in flight
    /// (e.g. "获取 FinancialJuice 数据…"). `None` = show the generic
    /// "Refreshing…".
    status: Option<String>,
    /// When the last auto/manual refresh was kicked off (drives Live mode).
    last_refresh: Instant,
    detail: Detail,
    msg: Option<String>,
    // Plumbing.
    handle: Handle,
    http: Client,
    tx: mpsc::Sender<UiEvent>,
    /// Background tasks spawned by the app; aborted on quit so tokio shutdown
    /// does not wait for a mid-flight network/LLM call.
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl App {
    fn new(
        rc: RuntimeConfig,
        config_path: String,
        handle: Handle,
        tx: mpsc::Sender<UiEvent>,
    ) -> Self {
        // Startup language comes from `[tui].default_language`, else English.
        let lang = rc
            .tui_default_language
            .as_deref()
            .and_then(Lang::parse)
            .unwrap_or_else(Lang::default_lang);
        // Data sources: prefer the set persisted by the `f` picker in the
        // config (`[tui].news_sources` / `[tui].calendar_source`). Fall back to
        // the language-default set only on first run / when nothing is stored,
        // so toggling language never changes the user's chosen sources.
        let news_mode = RunMode::Live;
        let news_sources = match rc.tui_news_sources.as_deref() {
            Some(list) if !list.is_empty() => {
                let set: HashSet<String> = list.iter().cloned().collect();
                let filtered: Vec<&'static str> = all_source_specs()
                    .iter()
                    .filter(|s| set.contains(s.id))
                    .map(|s| s.id)
                    .collect();
                // An empty intersection (e.g. all unknown ids) falls back to
                // the language default rather than fetching nothing.
                if filtered.is_empty() {
                    lang.default_news_sources()
                } else {
                    filtered
                }
            }
            _ => lang.default_news_sources(),
        };
        let calendar_source = rc
            .tui_calendar_source
            .as_deref()
            .and_then(CalendarSource::parse)
            .unwrap_or_else(|| lang.default_calendar_source());
        // Opening tab comes from `[tui].default_tab`, else the Home dashboard.
        let tab = rc
            .tui_default_tab
            .as_deref()
            .and_then(Tab::parse)
            .unwrap_or(Tab::Home);
        Self {
            lang,
            config_path,
            tab,
            help_open: false,
            picker_open: false,
            picker_state: ListState::default(),
            picker_news_sel: HashSet::new(),
            picker_cal_sel: calendar_source,
            analysis_on: !rc.no_analysis,
            translate_on: rc.force_translate,
            speech_on: !rc.no_speech,
            live_on: true,
            auto_speak: false,
            last_spoken_id: None,
            news_mode,
            news_sources,
            calendar_source,
            news_cache: HashMap::new(),
            news: Vec::new(),
            news_state: ListState::default(),
            news_error: None,
            calendar: Vec::new(),
            cal_state: TableState::default(),
            cal_served: calendar_source,
            calendar_error: None,
            refreshing: true,
            status: None,
            last_refresh: Instant::now(),
            detail: Detail::default(),
            msg: None,
            handle,
            http: Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
                .expect("TUI http client builds"),
            tx,
            tasks: Vec::new(),
            rc,
        }
    }

    /// Spawn a background task and keep its handle so it can be aborted on quit.
    fn spawn<F>(&mut self, fut: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        self.tasks.push(self.handle.spawn(fut));
    }

    /// Abort every background task so the runtime shuts down promptly.
    fn shutdown(&mut self) {
        for task in self.tasks.drain(..) {
            task.abort();
        }
    }

    fn i18n(&self) -> I18n {
        i18n::for_lang(self.lang)
    }

    /// Kick off a background refresh of news + calendar. The result arrives as
    /// a `UiEvent::Refreshed`; the draw loop keeps rendering meanwhile.
    fn refresh(&mut self) {
        self.refreshing = true;
        self.status = None;
        self.last_refresh = Instant::now();
        let tx = self.tx.clone();
        let i18n = self.i18n();
        let ids = self.news_sources.clone();
        let interval = self.rc.interval;
        let cal_src = self.calendar_source;
        let days = self.rc.calendar_days;
        self.spawn(async move {
            let result = fetch_all(&ids, interval, cal_src, days, i18n, tx.clone()).await;
            let _ = tx.send(UiEvent::Refreshed(result));
        });
    }

    /// In Live mode, re-trigger a refresh once `rc.interval` seconds have
    /// elapsed since the last one. No-op while a refresh is in flight, Live is
    /// off, or the interval hasn't passed.
    fn maybe_autorefresh(&mut self) {
        if !self.live_on || self.refreshing {
            return;
        }
        if self.last_refresh.elapsed() >= Duration::from_secs(self.rc.interval) {
            self.refresh();
        }
    }

    /// (Re)load the translation/analysis for the selected news item, if the
    /// corresponding toggles are on. Skips any part already cached for this
    /// item id, so a refresh that re-selects the same news doesn't re-run LLM
    /// work (e.g. re-analyze a headline we already analyzed).
    fn load_detail(&mut self) {
        let idx = match self.news_state.selected() {
            Some(i) => i,
            None => {
                self.detail = Detail::default();
                return;
            }
        };
        let item = match self.news.get(idx) {
            Some(item) => item.clone(),
            None => {
                self.detail = Detail::default();
                return;
            }
        };
        let cached = self.news_cache.get(&item.id).cloned();
        let has_translation = cached
            .as_ref()
            .and_then(|c| c.translation.as_deref())
            .is_some();
        let has_analysis = cached
            .as_ref()
            .and_then(|c| c.analysis.as_deref())
            .is_some();
        // Recompute only what's missing; a cached result is shown without a
        // background call (and only when its toggle is on, matching the
        // original "toggle off hides the pane" behaviour).
        let do_translate = self.translate_on && is_english(item.source) && !has_translation;
        let do_analysis = self.analysis_on && !has_analysis;
        self.detail = Detail {
            item_id: Some(item.id.clone()),
            translation: if self.translate_on && is_english(item.source) {
                cached.as_ref().and_then(|c| c.translation.clone())
            } else {
                None
            },
            analysis: if self.analysis_on {
                cached.as_ref().and_then(|c| c.analysis.clone())
            } else {
                None
            },
            loading_translation: do_translate,
            loading_analysis: do_analysis,
        };
        if !do_translate && !do_analysis {
            // No LLM work to run, but still signal the detail is ready so the
            // auto-read fires with the plain news content. Reading the news is
            // independent of analysis being enabled.
            let _ = self.tx.send(UiEvent::DetailReady {
                item_id: item.id.clone(),
                translation: None,
                analysis: None,
            });
            return;
        }
        let tx = self.tx.clone();
        let http = self.http.clone();
        let mc = self.rc.model.clone();
        let item_id = item.id.clone();
        let content = item.content.clone();
        self.spawn(async move {
            let translation = if do_translate {
                Some(
                    llm::translate(&http, &content, &mc.translate_backend, &mc.translate_prompt)
                        .await,
                )
            } else {
                None
            };
            // The analysis reads what would be spoken: translation for English
            // sources, the original content otherwise (matches the CLI).
            let spoke = translation.as_deref().unwrap_or(&content);
            let analysis = if do_analysis {
                llm::analyze(&http, spoke, &mc.analysis_backend, &mc.analysis_prompt).await
            } else {
                None
            };
            let _ = tx.send(UiEvent::DetailReady {
                item_id,
                translation,
                analysis,
            });
        });
    }

    /// Probe the configured analysis backend in the background. When the model
    /// is unreachable or rejects requests, `apply_ui_event` warns in the status
    /// bar and disables analysis so the UI doesn't silently produce empty
    /// analysis panes. No-op when analysis is already off.
    fn check_llm(&mut self) {
        if !self.analysis_on {
            return;
        }
        let tx = self.tx.clone();
        let http = self.http.clone();
        let backend = self.rc.model.analysis_backend.clone();
        self.spawn(async move {
            let _ = tx.send(UiEvent::LlmCheck {
                available: llm::available(&http, &backend).await,
            });
        });
    }

    /// Speak the selected news item when speech is on. Uses the translation
    /// when one is displayed, else the original content.
    fn speak_selected(&mut self) {
        if !self.speech_on {
            return;
        }
        let idx = match self.news_state.selected() {
            Some(i) => i,
            None => return,
        };
        let item = match self.news.get(idx) {
            Some(item) => item,
            None => return,
        };
        let text = if self.detail.item_id.as_deref() == Some(&item.id) {
            // Prefer the analysis when it's available; otherwise the same text
            // used for auto-read (translation for English sources, else content).
            if let Some(a) = &self.detail.analysis {
                a.clone()
            } else {
                self.detail
                    .translation
                    .clone()
                    .unwrap_or_else(|| item.content.clone())
            }
        } else {
            item.content.clone()
        };
        // `say` queues internally, so this never overlaps with other speech.
        say(&text, self.rc.rate, &self.rc.voice);
    }

    /// Pick the text to auto-read for a freshly refreshed item: the analysis
    /// when it is on and available, otherwise the same text `speak_selected`
    /// would use (translation for English sources, else the original content).
    fn auto_speak_text(&self, item_id: &str) -> Option<String> {
        let item = self.news.iter().find(|n| n.id == item_id)?;
        if self.analysis_on {
            if let Some(a) = &self.detail.analysis {
                return Some(a.clone());
            }
        }
        let spoke = if self.translate_on && is_english(item.source) {
            self.detail.translation.clone()
        } else {
            None
        };
        spoke.or_else(|| Some(item.content.clone()))
    }

    /// Apply a background result. Only stale detail results are dropped.
    fn apply_ui_event(&mut self, ev: UiEvent) {
        match ev {
            UiEvent::Status(s) => {
                // Reflect "获取 X 数据…" progress in the status bar. Only shown
                // while a refresh is actually in flight; stale events after the
                // refresh finished are ignored.
                if self.refreshing {
                    self.status = Some(s);
                }
            }
            UiEvent::DetailReady {
                item_id,
                translation,
                analysis,
            } => {
                // Always cache so a later visit to this item doesn't re-run the
                // LLM work (and so an in-flight result isn't lost if the user
                // navigates away before it lands).
                if translation.is_some() || analysis.is_some() {
                    let entry = self.news_cache.entry(item_id.clone()).or_default();
                    if let Some(tr) = &translation {
                        entry.translation = Some(tr.clone());
                    }
                    if let Some(an) = &analysis {
                        entry.analysis = Some(an.clone());
                    }
                }
                if self.detail.item_id.as_deref() != Some(item_id.as_str()) {
                    return; // selection moved on; ignore the stale result
                }
                if let Some(tr) = translation {
                    self.detail.translation = Some(tr);
                    self.detail.loading_translation = false;
                }
                if let Some(an) = analysis {
                    self.detail.analysis = Some(an);
                    self.detail.loading_analysis = false;
                }
                // Auto-read the freshly refreshed item (analysis if on, else
                // the spoken content) once its detail is ready.
                if self.auto_speak {
                    self.auto_speak = false;
                    if let Some(text) = self.auto_speak_text(&item_id) {
                        // `say` queues internally, so this never overlaps with
                        // other speech (e.g. a manual read while one is playing).
                        say(&text, self.rc.rate, &self.rc.voice);
                    }
                }
            }
            UiEvent::Refreshed(r) => {
                let mut news = r.news;
                news.sort_by_key(|a| std::cmp::Reverse(a.timestamp));
                news.truncate(MAX_NEWS);
                self.news = news;
                self.news_error = r.news_error;
                // Keep the user's selection across manual refreshes; on the
                // initial load (nothing selected yet) default to the latest
                // item (index 0, since the list is newest-first).
                let prev = self.news_state.selected();
                let new_sel = if self.news.is_empty() {
                    None
                } else if prev.is_none() || prev.unwrap() >= self.news.len() {
                    Some(0)
                } else {
                    prev
                };
                self.news_state.select(new_sel);
                // Calendar events shown newest-first, matching the news list
                // and covering both the Home dashboard and the Calendar tab.
                let mut calendar = r.calendar;
                calendar.sort_by_key(|e| std::cmp::Reverse(e.time));
                self.calendar = calendar;
                self.cal_served = r.cal_served;
                self.calendar_error = r.calendar_error;
                self.cal_state.select(None);
                if r.fell_back {
                    self.msg = Some(self.i18n().fallback_notice.to_string());
                }
                self.refreshing = false;
                self.status = None;
                // Load the detail for whatever is now selected (initial =
                // latest news) so translation/analysis populate automatically.
                if let Some(id) = self
                    .news_state
                    .selected()
                    .and_then(|i| self.news.get(i).map(|n| n.id.clone()))
                {
                    // Auto-speak when speech is on and this is news we haven't
                    // read yet (so unchanged refreshes don't re-read).
                    if self.speech_on && self.last_spoken_id.as_deref() != Some(id.as_str()) {
                        self.auto_speak = true;
                    }
                    self.last_spoken_id = Some(id);
                }
                if self.news_state.selected().is_some() {
                    self.load_detail();
                }
            }
            UiEvent::LlmCheck { available } => {
                if available {
                    return;
                }
                // The configured model is unusable: warn in the status bar and
                // auto-disable analysis so per-item calls don't silently fail.
                self.analysis_on = false;
                self.msg = Some(self.i18n().llm_unavailable.to_string());
                // Reset the detail pane so any "loading" analysis disappears.
                self.load_detail();
            }
        }
    }

    /// Handle one input event. Returns `true` to quit.
    fn handle_event(&mut self, ev: Event) -> bool {
        match ev {
            Event::Key(k) => self.handle_key(k),
            // Resize is handled implicitly by ratatui on the next draw.
            _ => false,
        }
    }

    fn handle_key(&mut self, k: KeyEvent) -> bool {
        // With the help overlay open, only `h`/Esc close it and `q` quits.
        if self.help_open {
            return match k.code {
                KeyCode::Esc | KeyCode::Char('h') => {
                    self.help_open = false;
                    false
                }
                KeyCode::Char('q') => true,
                _ => false,
            };
        }
        if self.picker_open {
            return self.handle_picker_key(k);
        }
        match k.code {
            KeyCode::Char('q') | KeyCode::Esc => true,
            KeyCode::Tab => {
                self.tab = self.tab.next();
                false
            }
            KeyCode::Left => {
                self.tab = Tab::Calendar;
                false
            }
            KeyCode::Right => {
                self.tab = Tab::News;
                false
            }
            KeyCode::Char('l') => {
                self.lang = self.lang.toggled();
                // Language only changes the UI chrome, not the selected data
                // sources — those are chosen independently via the `f` picker
                // (and persisted to the config).
                self.refresh();
                false
            }
            KeyCode::Char('h') => {
                self.help_open = true;
                false
            }
            KeyCode::Char('f') => {
                self.open_picker();
                false
            }
            KeyCode::Char('p') => {
                self.live_on = !self.live_on;
                false
            }
            KeyCode::Char('r') => {
                self.refresh();
                false
            }
            KeyCode::Char('a') => {
                self.analysis_on = !self.analysis_on;
                self.load_detail();
                // Re-probe when re-enabling, so the status warning and the
                // auto-off stay accurate if the model came back (or went away).
                self.check_llm();
                false
            }
            KeyCode::Char('t') => {
                self.translate_on = !self.translate_on;
                self.load_detail();
                false
            }
            KeyCode::Char('s') => {
                self.speech_on = !self.speech_on;
                false
            }
            KeyCode::Char('n') => {
                self.news_mode = next_news_mode(self.news_mode);
                self.news_sources = ids_for_mode(self.news_mode);
                self.refresh();
                false
            }
            KeyCode::Char('c') => {
                self.calendar_source = next_calendar_source(self.calendar_source);
                self.cal_served = self.calendar_source;
                self.refresh();
                false
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.scroll(1);
                false
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.scroll(-1);
                false
            }
            KeyCode::PageDown => {
                self.scroll_page(1);
                false
            }
            KeyCode::PageUp => {
                self.scroll_page(-1);
                false
            }
            KeyCode::Char('g') => {
                self.scroll_top();
                false
            }
            KeyCode::Char('G') => {
                self.scroll_bottom();
                false
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                self.speak_selected();
                false
            }
            _ => false,
        }
    }

    fn len(&self) -> usize {
        match self.tab {
            Tab::Calendar => self.calendar.len(),
            Tab::News | Tab::Home => self.news.len(),
        }
    }

    fn selected(&self) -> usize {
        match self.tab {
            Tab::Calendar => self.cal_state.selected().unwrap_or(0),
            Tab::News | Tab::Home => self.news_state.selected().unwrap_or(0),
        }
    }

    fn set_selected(&mut self, idx: usize) {
        match self.tab {
            Tab::Calendar => self.cal_state.select(Some(idx)),
            Tab::News | Tab::Home => {
                let changed = self.news_state.selected() != Some(idx);
                self.news_state.select(Some(idx));
                if changed {
                    self.load_detail();
                }
            }
        }
    }

    fn scroll(&mut self, delta: i64) {
        let len = self.len();
        if len == 0 {
            return;
        }
        let new = (self.selected() as i64 + delta).clamp(0, len as i64 - 1) as usize;
        self.set_selected(new);
    }

    fn scroll_page(&mut self, dir: i64) {
        let page = crossterm::terminal::size()
            .map(|(_, rows)| (rows as i64 / 2).max(1))
            .unwrap_or(10);
        self.scroll(dir * page);
    }

    fn scroll_top(&mut self) {
        self.set_selected(0);
    }

    fn scroll_bottom(&mut self) {
        let len = self.len();
        if len > 0 {
            self.set_selected(len - 1);
        }
    }

    /// Open the data-source picker, seeding the working selection from the
    /// currently active sources.
    fn open_picker(&mut self) {
        self.picker_news_sel = self.news_sources.iter().copied().collect();
        self.picker_cal_sel = self.calendar_source;
        self.picker_state.select(Some(0));
        self.picker_open = true;
    }

    /// Apply the picker's working selection and close the popup.
    fn apply_picker(&mut self) {
        // News sources keep the registry's display order; calendar is single.
        self.news_sources = all_source_specs()
            .iter()
            .filter(|s| self.picker_news_sel.contains(&s.id))
            .map(|s| s.id)
            .collect();
        self.calendar_source = self.picker_cal_sel;
        self.cal_served = self.calendar_source;
        self.picker_open = false;
        // Remember this selection: persist it to the config so the next start
        // opens with the same data sources.
        if let Err(e) = crate::cli_config::save_tui_data_sources(
            &self.config_path,
            &self.news_sources,
            self.calendar_source.name(),
        ) {
            self.msg = Some(format!("保存数据源配置失败：{e}"));
        }
        self.refresh();
    }

    /// Toggle the item under the cursor: news sources are multi-select
    /// (added/removed from the set), the calendar is single-select (radio).
    fn picker_toggle(&mut self) {
        let items = picker_items();
        let idx = self.picker_state.selected().unwrap_or(0);
        match items.get(idx) {
            Some(PickerItem::News(id)) => {
                if self.picker_news_sel.contains(id) {
                    self.picker_news_sel.remove(id);
                } else {
                    self.picker_news_sel.insert(*id);
                }
            }
            Some(PickerItem::Calendar(c)) => {
                self.picker_cal_sel = *c;
            }
            None => {}
        }
    }

    /// Keys while the data-source picker popup is open.
    fn handle_picker_key(&mut self, k: KeyEvent) -> bool {
        match k.code {
            // Esc / `f` close without applying.
            KeyCode::Esc | KeyCode::Char('f') => {
                self.picker_open = false;
                false
            }
            // Enter applies the selection and closes.
            KeyCode::Enter => {
                self.apply_picker();
                false
            }
            // Space toggles the item under the cursor.
            KeyCode::Char(' ') => {
                self.picker_toggle();
                false
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.picker_move(1);
                false
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.picker_move(-1);
                false
            }
            KeyCode::PageDown => {
                self.picker_move(self.page_step());
                false
            }
            KeyCode::PageUp => {
                self.picker_move(-self.page_step());
                false
            }
            KeyCode::Char('g') => {
                self.picker_state.select(Some(0));
                false
            }
            KeyCode::Char('G') => {
                let len = picker_items().len();
                if len > 0 {
                    self.picker_state.select(Some(len - 1));
                }
                false
            }
            _ => false,
        }
    }

    /// Move the picker cursor by `delta`, clamped to the list bounds.
    fn picker_move(&mut self, delta: i64) {
        let len = picker_items().len();
        if len == 0 {
            return;
        }
        let cur = self.picker_state.selected().unwrap_or(0) as i64;
        let new = (cur + delta).clamp(0, len as i64 - 1) as usize;
        self.picker_state.select(Some(new));
    }

    /// Same half-screen step used for list scrolling, reused by the picker.
    fn page_step(&self) -> i64 {
        crossterm::terminal::size()
            .map(|(_, rows)| (rows as i64 / 2).max(1))
            .unwrap_or(10)
    }
}

/// Fetch a fresh news + calendar snapshot. Runs inside a background task.
/// `tx` is used to stream per-source progress (`UiEvent::Status`) so the UI can
/// show e.g. "获取 FinancialJuice 数据…" while the slow source is in flight.
async fn fetch_all(
    ids: &[&str],
    interval: u64,
    cal_src: CalendarSource,
    days: u64,
    i18n: I18n,
    tx: mpsc::Sender<UiEvent>,
) -> RefreshResult {
    // News: one concurrent sweep over the selected sources, capped at 24h back.
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let errors_cb = errors.clone();
    let status_tx = tx.clone();
    let mut poller = Poller::new()
        .backfill(BACKFILL_MIN)
        .on_error(move |id, e| {
            errors_cb.lock().unwrap().push(format!("[{id}] {e}"));
        })
        .on_progress(move |name| {
            let _ = status_tx.send(UiEvent::Status(i18n.fetching_source.replace("{}", name)));
        });
    for (source, src_interval) in sources_for_ids(ids, Duration::from_secs(interval)) {
        poller = poller.with_source(source, src_interval);
    }
    let news = poller.poll_once().await;
    let news_error = if errors.lock().unwrap().is_empty() {
        None
    } else {
        Some(errors.lock().unwrap().join("; "))
    };

    // Calendar: past-week window. The Investing→Wallstreetcn fallback lives in
    // `CalendarSource::fetch_with_fallback`, so the TUI just consumes the result.
    let _ = tx.send(UiEvent::Status(i18n.fetching_calendar.to_string()));
    let end = Utc::now();
    let start = end - ChronoDuration::days(days as i64);
    let (calendar, cal_served, calendar_error, fell_back) =
        match cal_src.fetch_with_fallback(start, end).await {
            Ok(fetch) => (fetch.events, fetch.served, None, fetch.fell_back),
            Err(e) => (Vec::new(), cal_src, Some(e), false),
        };

    RefreshResult {
        news,
        news_error,
        calendar,
        cal_served,
        calendar_error,
        fell_back,
    }
}

/// Cycle to the next news run mode.
fn next_news_mode(mode: RunMode) -> RunMode {
    let modes = tui_modes();
    let idx = modes.iter().position(|m| *m == mode).unwrap_or(0);
    modes[(idx + 1) % modes.len()]
}

/// Cycle to the other calendar provider.
fn next_calendar_source(src: CalendarSource) -> CalendarSource {
    match src {
        CalendarSource::Investing => CalendarSource::Wallstreetcn,
        CalendarSource::Wallstreetcn => CalendarSource::Investing,
    }
}

/// Enter the TUI. Restores the terminal on the way out (including on error).
/// `config_path` is the config file whose `[tui]` section records the chosen
/// data sources.
pub fn run(rc: &RuntimeConfig, config_path: &str) -> io::Result<()> {
    let handle = Handle::current();
    let (tx, rx) = mpsc::channel();
    let app = Arc::new(Mutex::new(App::new(
        rc.clone(),
        config_path.to_string(),
        handle,
        tx,
    )));

    let mut terminal = ratatui::init();
    let result = (|| {
        // First frame: show "Refreshing…" while the initial load runs.
        {
            let mut guard = app.lock().unwrap();
            terminal.draw(|f| draw::draw(f, &mut guard))?;
        }
        {
            let mut guard = app.lock().unwrap();
            guard.refresh();
            guard.check_llm();
        }
        event_loop(&mut terminal, app, rx)
    })();
    ratatui::restore();
    result
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    app: Arc<Mutex<App>>,
    rx: mpsc::Receiver<UiEvent>,
) -> io::Result<()> {
    loop {
        // Apply any finished background work first.
        while let Ok(ev) = rx.try_recv() {
            let mut guard = app.lock().unwrap();
            guard.apply_ui_event(ev);
        }

        {
            let mut guard = app.lock().unwrap();
            guard.maybe_autorefresh();
            terminal.draw(|f| draw::draw(f, &mut guard))?;
        }

        if event::poll(Duration::from_millis(100))? {
            let ev = event::read()?;
            let mut guard = app.lock().unwrap();
            if guard.handle_event(ev) {
                guard.shutdown();
                // Stop any in-flight / queued speech so quitting the TUI
                // doesn't keep reading news aloud in the background.
                guard.handle.block_on(say_stop());
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_mode_cycles_through_all_modes() {
        let modes = tui_modes();
        let mut mode = modes[0];
        let seen: Vec<RunMode> = (0..modes.len())
            .map(|_| {
                mode = next_news_mode(mode);
                mode
            })
            .collect();
        // Every mode is visited, and we wrap back to the first.
        assert_eq!(seen.len(), modes.len());
        assert_eq!(seen[modes.len() - 1], modes[0]);
        for m in modes {
            assert!(seen.contains(&m), "mode {m:?} never visited");
        }
    }

    #[test]
    fn calendar_source_cycles_both_ways() {
        assert_eq!(
            next_calendar_source(CalendarSource::Investing),
            CalendarSource::Wallstreetcn
        );
        assert_eq!(
            next_calendar_source(CalendarSource::Wallstreetcn),
            CalendarSource::Investing
        );
    }

    #[test]
    fn tab_cycles() {
        assert_eq!(Tab::Home.next(), Tab::News);
        assert_eq!(Tab::News.next(), Tab::Calendar);
        assert_eq!(Tab::Calendar.next(), Tab::Home);
    }

    #[test]
    fn tab_parses_known_and_unknown() {
        assert_eq!(Tab::parse("home"), Some(Tab::Home));
        assert_eq!(Tab::parse("news"), Some(Tab::News));
        assert_eq!(Tab::parse("calendar"), Some(Tab::Calendar));
        assert_eq!(Tab::parse("Home"), Some(Tab::Home)); // case-insensitive
        assert_eq!(Tab::parse("bogus"), None);
    }
}
