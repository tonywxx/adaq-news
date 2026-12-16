//! Interactive ratatui terminal app: an economic-calendar tab and a news tab
//! with per-item translation/analysis and TTS, all adjustable at runtime.
//!
//! The shape of this module is one reducer and a list of commands:
//!
//! ```text
//!   TuiEvent ──► App::reduce ──► Vec<Command> ──► the event loop performs them
//! ```
//!
//! Every state transition — keys, background results, the refresh timer — crosses
//! that one interface, and nothing else mutates `App`. That split is what makes the
//! behaviour testable: [`App::reduce`] is asserted with no terminal, no network, no
//! disk and no clock (a test supplies its own `Instant`), while the effectful
//! actions — speaking, writing the config, spawning background work — have exactly
//! one call site each, in [`perform`].
//!
//! Rendering still takes `&mut App`, because `ratatui`'s stateful widgets mutate
//! their list/table state to lay out the scroll offset. That is *why* the selection
//! rules live in [`NewsList`](news_store::NewsList),
//! [`CalendarList`](calendar_store::CalendarList) and
//! [`PickerState`](picker::PickerState) rather than in this file's key handler: the
//! cursor decision is made somewhere a test can reach, and the widget is only told
//! where to draw the result.

mod calendar_store;
mod detail_store;
mod draw;
mod i18n;
mod news_store;
mod picker;

use std::collections::HashSet;
use std::io;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(test)]
use adaq_news::CalendarEvent;
use adaq_news::model::NewsItem;
use adaq_news::sources::fetch;
use adaq_news::sources::registry::{
    PRESETS, all_source_specs, ids_for_mode, is_english, source_display, sources_for_ids, tui_modes,
};
use adaq_news::{CalendarSource, Poller, RunMode};
use chrono::{Duration as ChronoDuration, Utc};
use crossterm::event::{self, Event, KeyCode, KeyEvent};
use ratatui::DefaultTerminal;
use reqwest::Client;
use tokio::runtime::Handle;

use crate::cli_config::RuntimeConfig;
use crate::enrichment;
use crate::llm;
use crate::{say, say_stop};

use calendar_store::CalendarList;
use detail_store::DetailStore;
use i18n::{I18n, Lang};
use news_store::NewsList;
use picker::PickerState;

fn item_key(item: &NewsItem) -> String {
    format!("{}:{}", item.source, item.id)
}
/// Cap on the number of news items kept in the list.
const MAX_NEWS: usize = 500;
/// Half a screen, for page-up/down before the terminal size is known.
const DEFAULT_PAGE: i64 = 10;

/// Everything that can change the app's state, from one of three origins.
enum TuiEvent {
    Key(KeyEvent),
    /// A result from a background task.
    Ui(UiEvent),
    /// The loop's tick, carrying the instant so "is it time to refresh?" is a
    /// comparison the reducer makes — and a test can pin.
    Tick(Instant),
}

/// Results delivered from background tasks back to the event loop.
enum UiEvent {
    /// A detail load (translation + analysis) finished for a news item.
    DetailReady {
        item_id: String,
        translation: Option<String>,
        analysis: Option<String>,
    },
    Refreshed(RefreshResult),
    Calendar(u64, Result<adaq_news::calendar::CalendarFetch, String>),
    /// Progress while a refresh is in flight: which data source is currently being
    /// fetched (e.g. "获取 FinancialJuice 数据…"). Replaces the generic
    /// "Refreshing…" so the user can see where a slow refresh is stuck.
    Status(u64, String),
    /// The LLM health check finished. `available=false` means the configured model
    /// is unusable, so analysis was disabled and a notice was shown.
    LlmCheck {
        available: bool,
    },
}

type Health = Vec<(&'static str, adaq_news::poller::SourceHealth)>;

struct RefreshResult {
    health: Health,
    also_reported: std::collections::HashMap<String, Vec<&'static str>>,
    news: Vec<NewsItem>,
    news_error: Option<String>,
    generation: u64,
}

/// What the reducer asked the outside world to do. The loop runs them in order, so
/// a `Quit` last in the list still lets everything before it land.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    /// Re-fetch news + calendar in the background.
    Refresh,
    /// (Re)load the detail pane for the selected item.
    LoadDetail,
    /// Probe the configured analysis backend.
    CheckLlm,
    /// Read this text aloud.
    Speak(String),
    /// Record the picker's data-source choice in the config file.
    Persist {
        news: Vec<&'static str>,
        calendar: &'static str,
    },
    /// Leave the event loop, abort background work, stop speech.
    Quit,
}

/// Which end of the current list the cursor jumps to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Selection {
    First,
    Last,
}

/// The three tabs. `Home` is the dashboard (default); `News` and `Calendar` are
/// dedicated full-screen pages reached with Tab.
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

    /// Whether the scrolling keys drive the news list on this tab. `Home` shows
    /// the same newest-first news as the News page, so they move together.
    fn is_news(self) -> bool {
        matches!(self, Self::News | Self::Home)
    }

    /// Parse a `[tui].default_tab` string: `home` (default), `news`, or `calendar`.
    /// Returns `None` for unknown values so the caller can fall back to the
    /// built-in default.
    fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "home" => Some(Self::Home),
            "news" => Some(Self::News),
            "calendar" => Some(Self::Calendar),
            _ => None,
        }
    }
}

/// The whole TUI state. Held behind a `Mutex` so the event loop can reduce it and
/// the draw loop can read it.
struct App {
    rc: RuntimeConfig,
    session: Arc<tokio::sync::Mutex<NewsSession>>,
    pending_refresh: bool,
    news_busy: bool,
    generation: u64,
    calendar_task: Option<tokio::task::JoinHandle<()>>,
    calendar_generation: u64,
    fetching_calendar: Option<CalendarSource>,
    /// Path to the config file, used to persist the data-source selection chosen in
    /// the `f` picker.
    config_path: String,
    lang: Lang,
    tab: Tab,
    help_open: bool,
    health_open: bool,
    health: Health,
    also_reported: std::collections::HashMap<String, Vec<&'static str>>,
    /// The `f` popup: its own open/closed state, cursor, and working selection.
    picker: PickerState,
    // Runtime-adjustable settings (start from the resolved config).
    analysis_on: bool,
    translate_on: bool,
    speech_on: bool,
    /// When on, news + calendar are refreshed automatically every `rc.interval`
    /// seconds; when off, refresh is paused.
    live_on: bool,
    /// Set when a refresh completes and the selected (latest) item should be spoken
    /// automatically once its detail (analysis/translation) is ready.
    auto_speak: bool,
    /// Id of the item last considered for auto-speak, so unchanged refreshes don't
    /// re-read the same news.
    last_spoken_id: Option<String>,
    /// Which preset the `n` key sits on, or `None` when the user hand-picked a set
    /// that is not any preset — so `n` restarts the cycle instead of resuming from
    /// a mode the status bar never showed.
    news_mode: Option<RunMode>,
    /// Selected news source ids (multi-select). Empty = no news fetched.
    news_sources: Vec<&'static str>,
    calendar_source: CalendarSource,
    // Data, each owning its own cursor rules.
    news: NewsList,
    news_error: Option<String>,
    calendar: CalendarList,
    calendar_error: Option<String>,
    /// Detail on screen plus the per-item cache behind it.
    details: DetailStore,
    refreshing: bool,
    /// Per-source progress shown in the status bar while a refresh is in flight
    /// (e.g. "获取 FinancialJuice 数据…"). `None` = show the generic "Refreshing…".
    status: Option<String>,
    /// When the last auto/manual refresh was kicked off (drives Live mode).
    last_refresh: Instant,
    msg: Option<String>,
    /// Half the terminal's height. Supplied by the event loop so the reducer never
    /// asks crossterm anything.
    page: i64,
    // Plumbing.
    handle: Handle,
    http: Client,
    tx: mpsc::Sender<UiEvent>,
    /// Background tasks spawned by the app; aborted on quit so tokio shutdown does
    /// not wait for a mid-flight network/LLM call.
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl App {
    fn new(
        rc: RuntimeConfig,
        config_path: String,
        handle: Handle,
        tx: mpsc::Sender<UiEvent>,
        started: Instant,
    ) -> Self {
        // Startup language comes from `[tui].default_language`, else English.
        let lang = rc
            .tui_default_language
            .as_deref()
            .and_then(Lang::parse)
            .unwrap_or_else(Lang::default_lang);
        // Data sources: prefer the set persisted by the `f` picker
        // (`[tui].news_sources`), falling back to the language default only when
        // nothing usable is stored — so toggling language never silently changes
        // the sources a user picked.
        let persisted = persisted_sources(rc.tui_news_sources.as_deref());
        let news_sources = if persisted.is_empty() {
            lang.default_news_sources()
        } else {
            persisted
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
            news_mode: mode_matching(&news_sources),
            lang,
            config_path,
            tab,
            help_open: false,
            health_open: false,
            health: vec![],
            also_reported: Default::default(),
            picker: PickerState::new(),
            analysis_on: !rc.no_analysis,
            translate_on: rc.force_translate,
            speech_on: !rc.no_speech,
            live_on: true,
            auto_speak: false,
            last_spoken_id: None,
            news_sources,
            calendar_source,
            details: DetailStore::default(),
            news: NewsList::new(),
            news_error: None,
            calendar: CalendarList::new(calendar_source),
            calendar_error: None,
            refreshing: true,
            status: None,
            last_refresh: started,
            msg: None,
            page: DEFAULT_PAGE,
            handle,
            http: fetch::llm_client(),
            tx,
            tasks: Vec::new(),
            generation: 0,
            pending_refresh: false,
            news_busy: false,
            calendar_task: None,
            calendar_generation: 0,
            fetching_calendar: None,
            session: Arc::new(tokio::sync::Mutex::new(NewsSession::new(rc.backfill))),
            rc,
        }
    }

    /// An app for tests: no terminal, no config file, no network. Needs to run
    /// inside a runtime because `App` carries the `Handle` it spawns on — the
    /// reducer never touches it, so any runtime will do.
    #[cfg(test)]
    fn for_test(started: Instant) -> Self {
        let (tx, _rx) = mpsc::channel();
        let mut app = Self::new(
            RuntimeConfig::default(),
            String::new(),
            Handle::current(),
            tx,
            started,
        );
        app.refreshing = false;
        app
    }

    fn i18n(&self) -> I18n {
        i18n::for_lang(self.lang)
    }

    // ---------------------------------------------------------------- reducer

    /// The one place state changes. Returns what the caller must then do.
    fn reduce(&mut self, ev: TuiEvent) -> Vec<Command> {
        match ev {
            TuiEvent::Key(k) => self.reduce_key(k),
            TuiEvent::Ui(ev) => self.reduce_ui(ev),
            TuiEvent::Tick(now) => self.reduce_tick(now),
        }
    }

    /// Live mode: re-trigger a refresh once `rc.interval` has elapsed since the
    /// last one. No-op while a refresh is in flight or when Live is off.
    fn reduce_tick(&mut self, now: Instant) -> Vec<Command> {
        if !self.live_on
            || self.refreshing
            || now.duration_since(self.last_refresh) < Duration::from_secs(self.rc.interval)
        {
            return vec![];
        }
        self.last_refresh = now;
        self.refreshing = true;
        vec![Command::Refresh]
    }

    fn reduce_key(&mut self, k: KeyEvent) -> Vec<Command> {
        // An open overlay owns the keyboard.
        if self.health_open {
            if matches!(k.code, KeyCode::Esc | KeyCode::Char('H')) {
                self.health_open = false;
            }
            return vec![];
        }
        if self.help_open {
            return match k.code {
                KeyCode::Esc | KeyCode::Char('h') => {
                    self.help_open = false;
                    vec![]
                }
                KeyCode::Char('q') => vec![Command::Quit],
                _ => vec![],
            };
        }
        if self.picker.is_open() {
            return self.reduce_picker_key(k);
        }
        match k.code {
            KeyCode::Char('q') | KeyCode::Esc => vec![Command::Quit],
            KeyCode::Tab => {
                self.tab = self.tab.next();
                vec![]
            }
            KeyCode::Left => {
                self.tab = Tab::Calendar;
                vec![]
            }
            KeyCode::Right => {
                self.tab = Tab::News;
                vec![]
            }
            KeyCode::Char('l') => {
                // Language changes the UI chrome only — the data sources are chosen
                // independently with `f` and persisted. The refresh is so the status
                // strings that are already on screen get re-rendered in the new
                // language rather than staying in the old one.
                self.lang = self.lang.toggled();
                vec![Command::Refresh]
            }
            KeyCode::Char('H') => {
                self.health_open = true;
                vec![]
            }
            KeyCode::Char('h') => {
                self.help_open = true;
                vec![]
            }
            KeyCode::Char('f') => {
                self.picker.open(&self.news_sources, self.calendar_source);
                vec![]
            }
            KeyCode::Char('p') => {
                self.live_on = !self.live_on;
                vec![]
            }
            KeyCode::Char('r') => vec![Command::Refresh],
            KeyCode::Char('a') => {
                self.analysis_on = !self.analysis_on;
                // Re-probe when re-enabling, so the status warning and the auto-off
                // stay accurate if the model came back (or went away).
                vec![Command::LoadDetail, Command::CheckLlm]
            }
            KeyCode::Char('t') => {
                self.translate_on = !self.translate_on;
                vec![Command::LoadDetail]
            }
            KeyCode::Char('s') => {
                self.speech_on = !self.speech_on;
                vec![]
            }
            KeyCode::Char('n') => {
                let mode = next_news_mode(self.news_mode);
                self.news_mode = Some(mode);
                self.news_sources = ids_for_mode(mode).to_vec();
                vec![Command::Refresh]
            }
            KeyCode::Char('c') => {
                self.calendar_source = next_calendar_source(self.calendar_source);
                // Rebuild the table so its cursor and its "served by" label cannot
                // disagree with the provider now being asked for.
                self.calendar = CalendarList::new(self.calendar_source);
                vec![Command::Refresh]
            }
            KeyCode::Char('j') | KeyCode::Down => self.scroll(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll(-1),
            KeyCode::PageDown => self.scroll(self.page),
            KeyCode::PageUp => self.scroll(-self.page),
            KeyCode::Char('g') => self.scroll_to(Selection::First),
            KeyCode::Char('G') => self.scroll_to(Selection::Last),
            KeyCode::Enter | KeyCode::Char(' ') => self.read_selected(),
            _ => vec![],
        }
    }

    fn reduce_picker_key(&mut self, k: KeyEvent) -> Vec<Command> {
        match k.code {
            // Esc / `f` close without applying.
            KeyCode::Esc | KeyCode::Char('f') => {
                self.picker.close();
                vec![]
            }
            KeyCode::Char('d') => {
                self.picker
                    .open(ids_for_mode(RunMode::Live), self.picker.calendar_sel());
                vec![]
            }
            // Enter applies the working copy and closes.
            KeyCode::Enter => {
                let (news, calendar) = self.picker.apply();
                let calendar_name = calendar.name();
                self.news_sources = news.clone();
                self.news_mode = mode_matching(&news);
                self.calendar_source = calendar;
                self.calendar = CalendarList::new(calendar);
                vec![
                    Command::Persist {
                        news,
                        calendar: calendar_name,
                    },
                    Command::Refresh,
                ]
            }
            // Space toggles the row under the cursor.
            KeyCode::Char(' ') => {
                self.picker.toggle();
                vec![]
            }
            KeyCode::Char('j') | KeyCode::Down => self.picker_cursor(1),
            KeyCode::Char('k') | KeyCode::Up => self.picker_cursor(-1),
            KeyCode::PageDown => self.picker_cursor(self.page),
            KeyCode::PageUp => self.picker_cursor(-self.page),
            KeyCode::Char('g') => {
                self.picker.select_first();
                vec![]
            }
            KeyCode::Char('G') => {
                self.picker.select_last();
                vec![]
            }
            _ => vec![],
        }
    }

    fn picker_cursor(&mut self, delta: i64) -> Vec<Command> {
        self.picker.move_cursor(delta);
        vec![]
    }

    /// Apply a background result. Only stale detail results are dropped.
    fn reduce_ui(&mut self, ev: UiEvent) -> Vec<Command> {
        match ev {
            UiEvent::Status(generation, s) => {
                // "获取 X 数据…" shows in the status bar, but only while a refresh is
                // actually in flight: a late callback after it finished must not
                // resurrect a stale one.
                if self.refreshing && generation == self.generation {
                    self.status = Some(s);
                }
                vec![]
            }
            UiEvent::DetailReady {
                item_id,
                translation,
                analysis,
            } => {
                let shown = self.details.cache_and_show(&item_id, translation, analysis);
                // Auto-read the freshly refreshed item once its detail is ready.
                // The flag clears either way, so a stale completion cannot leave
                // auto-read armed into the next refresh.
                if !self.auto_speak {
                    return vec![];
                }
                self.auto_speak = false;
                if !shown {
                    return vec![];
                }
                self.spoken_text(&item_id)
                    .map(Command::Speak)
                    .into_iter()
                    .collect()
            }
            UiEvent::Refreshed(r) if r.generation == self.generation && self.pending_refresh => {
                self.pending_refresh = false;
                self.news_busy = false;
                self.refreshing = false;
                vec![Command::Refresh]
            }
            UiEvent::Refreshed(r) if r.generation == self.generation => self.reduce_refreshed(r),
            UiEvent::Calendar(generation, result)
                if generation == self.calendar_generation
                    && self
                        .fetching_calendar
                        .is_none_or(|src| src == self.calendar_source) =>
            {
                match result {
                    Ok(mut data) => {
                        if data.fell_back() {
                            self.msg = Some(self.i18n().fallback_notice.to_string());
                        }
                        data.events.sort_by_key(|e| std::cmp::Reverse(e.time));
                        self.calendar.set_items(data.events, data.served);
                        self.calendar_error = None;
                    }
                    Err(e) => self.calendar_error = Some(e),
                }
                vec![]
            }
            UiEvent::Calendar(..) | UiEvent::Refreshed(_) => vec![],
            UiEvent::LlmCheck { available } => {
                if available {
                    return vec![];
                }
                // The configured model is unusable: warn in the status bar and
                // auto-disable analysis so per-item calls don't silently fail.
                self.analysis_on = false;
                self.msg = Some(self.i18n().llm_unavailable.to_string());
                // Reload the pane so any "loading" analysis disappears.
                vec![Command::LoadDetail]
            }
        }
    }

    fn reduce_refreshed(&mut self, r: RefreshResult) -> Vec<Command> {
        let mut news = r.news;
        news.sort_by_key(|a| std::cmp::Reverse(a.timestamp));
        news.truncate(MAX_NEWS);
        self.news.set_items(news);
        self.news_error = r.news_error;
        self.health = r.health;
        self.also_reported = r.also_reported;
        self.news_busy = false;

        self.details.retain(self.news.items());
        if self.news.selected().is_none() {
            self.details.detail.clear();
            self.auto_speak = false;
        }
        self.refreshing = false;
        self.status = None;

        // Auto-speak whatever is now under the cursor (initially the latest news)
        // when speech is on and this is news we haven't read yet, so an unchanged
        // refresh doesn't re-read.
        if let Some(id) = self.news.selected_item().map(item_key) {
            if self.speech_on && self.last_spoken_id.as_deref() != Some(id.as_str()) {
                self.auto_speak = true;
            }
            self.last_spoken_id = Some(id);
        }
        if self.news.selected().is_some() {
            return vec![Command::LoadDetail];
        }
        vec![]
    }

    // -------------------------------------------------------- reducer helpers

    /// Move the current tab's cursor, reloading the detail pane when that moved the
    /// *news* selection (the calendar pane is derived, not fetched).
    fn scroll(&mut self, delta: i64) -> Vec<Command> {
        let before = self.news.selected();
        if self.tab.is_news() {
            self.news.move_selected(delta);
        } else {
            self.calendar.move_selected(delta);
        }
        self.after_move(before)
    }

    fn scroll_to(&mut self, to: Selection) -> Vec<Command> {
        let before = self.news.selected();
        match (self.tab.is_news(), to) {
            (true, Selection::First) => self.news.select_first(),
            (true, Selection::Last) => self.news.select_last(),
            (false, Selection::First) => self.calendar.select_first(),
            (false, Selection::Last) => self.calendar.select_last(),
        }
        self.after_move(before)
    }

    fn after_move(&mut self, before: Option<usize>) -> Vec<Command> {
        if self.tab.is_news() && before != self.news.selected() {
            self.auto_speak = false;
            vec![Command::LoadDetail]
        } else {
            vec![]
        }
    }

    /// The text to read aloud for one item: the analysis when analysis is on and
    /// present, else the translation when that is on for an English source, else the
    /// item's own content.
    fn spoken_text(&self, item_id: &str) -> Option<String> {
        let item = self
            .news
            .selected_item()
            .filter(|n| item_key(n) == item_id)?;
        Some(self.details.detail.spoke(
            &item.content,
            self.analysis_on,
            self.translate_on,
            is_english(item.source),
        ))
    }

    /// `Enter` / space: read the selected item. A pane left over from a previously
    /// selected headline must not be read for this one, so the pane's text is used
    /// only when it still describes the selected item.
    fn read_selected(&self) -> Vec<Command> {
        if !self.speech_on {
            return vec![];
        }
        let Some(item) = self.news.selected_item() else {
            return vec![];
        };
        let text = if self.details.detail.item_id.as_deref() == Some(item_key(item).as_str()) {
            self.spoken_text(&item_key(item))
        } else {
            Some(item.content.clone())
        };
        text.map(Command::Speak).into_iter().collect()
    }

    // ----------------------------------------------------------- side effects
    //
    // The only places the TUI touches the world outside `App`. The event loop
    // reaches them through `perform`, never from inside a reducer.

    /// Spawn a background task and keep its handle so it can be aborted on quit.
    fn spawn<F>(&mut self, fut: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        self.tasks.retain(|t| !t.is_finished());
        self.tasks.push(self.handle.spawn(fut));
    }

    /// Abort every background task so the runtime shuts down promptly.
    fn shutdown(&mut self) {
        if let Some(task) = self.calendar_task.take() {
            task.abort();
        }
        for task in self.tasks.drain(..) {
            task.abort();
        }
    }

    /// Kick off a background refresh of news + calendar. The result arrives as a
    /// `UiEvent::Refreshed`, so the draw loop never blocks on the network.
    fn refresh(&mut self) {
        self.refreshing = true;
        self.status = None;
        self.last_refresh = Instant::now();
        let tx = self.tx.clone();
        let i18n = self.i18n();
        let ids = self.news_sources.clone();
        let cal_src = self.calendar_source;
        let days = self.rc.calendar_days;
        if self.news_busy {
            self.pending_refresh = true;
            return;
        }
        self.news_busy = true;
        self.generation += 1;
        let generation = self.generation;
        let session = self.session.clone();
        if self.fetching_calendar != Some(cal_src)
            || self.calendar_task.as_ref().is_none_or(|t| t.is_finished())
        {
            self.fetching_calendar = Some(cal_src);
            self.calendar_generation = generation;
            let cal_tx = tx.clone();
            if let Some(old) = self.calendar_task.take() {
                old.abort();
            }
            self.calendar_task = Some(self.handle.spawn(async move {
                let now = Utc::now();
                let result = cal_src
                    .fetch_with_fallback(
                        now - ChronoDuration::days(days as i64),
                        now + ChronoDuration::days(1),
                    )
                    .await;
                let _ = cal_tx.send(UiEvent::Calendar(generation, result));
            }));
        }
        self.status = Some(i18n.fetching_calendar.into());
        self.spawn(async move {
            let mut session = session.lock().await;
            let status_tx = tx.clone();
            let poller = std::mem::take(&mut session.poller).on_progress(move |id| {
                let _ = status_tx.send(UiEvent::Status(
                    generation,
                    i18n.fetching_source.replace("{}", &source_display(id)),
                ));
            });
            session.poller = poller;
            let result = session.refresh(&ids, generation).await;
            let _ = tx.send(UiEvent::Refreshed(result));
        });
    }

    /// (Re)load the translation/analysis for the selected news item. What is worth
    /// computing — and what is already paid for — is
    /// [`Detail`](detail_store::Detail)'s decision; this turns the resulting plan
    /// into background work.
    fn load_detail(&mut self) {
        let Some(item) = self.news.selected_item().cloned() else {
            self.details.detail.clear();
            return;
        };
        let key = item_key(&item);
        let cached = self.details.cached(&key).cloned();
        let is_english = is_english(item.source);
        let have = enrichment::Have {
            translation: cached.as_ref().is_some_and(|c| c.translation.is_some()),
            analysis: cached.as_ref().is_some_and(|c| c.analysis.is_some()),
        };
        let plan = enrichment::requested(is_english, self.analysis_on, self.translate_on, have);
        self.details.detail.begin(
            &key,
            cached.as_ref(),
            self.translate_on && is_english,
            self.analysis_on,
            plan,
        );
        if plan.is_noop() {
            // Nothing to compute, but still report the pane as ready so the
            // auto-read fires with the plain news content. Reading the news is
            // independent of analysis being enabled.
            let _ = self.tx.send(UiEvent::DetailReady {
                item_id: key,
                translation: None,
                analysis: None,
            });
            return;
        }
        let tx = self.tx.clone();
        let http = self.http.clone();
        let mc = self.rc.model.clone();
        self.spawn(async move {
            let outcome = enrichment::enrich(&http, &item.content, plan, &mc).await;
            let _ = tx.send(UiEvent::DetailReady {
                item_id: key,
                translation: outcome.translation,
                analysis: outcome.analysis,
            });
        });
    }

    /// Probe the configured analysis backend in the background. An unreachable
    /// model comes back as `UiEvent::LlmCheck`, which disables analysis.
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

    /// Record the picker's choice in the config file so the next start opens with
    /// the same data sources.
    fn persist(&mut self, news: &[&'static str], calendar: &str) {
        if let Err(e) = crate::cli_config::save_tui_data_sources(&self.config_path, news, calendar)
        {
            self.msg = Some(format!("保存数据源配置失败：{e}"));
        }
    }
}

/// The ids from `stored` that are still registered sources, in registry display
/// order — so a config written by an older build, or edited by hand, degrades to
/// the language default instead of fetching nothing.
fn persisted_sources(stored: Option<&[String]>) -> Vec<&'static str> {
    let Some(list) = stored else {
        return vec![];
    };
    let wanted: HashSet<String> = list.iter().cloned().collect();
    all_source_specs()
        .iter()
        .filter(|s| wanted.contains(s.id))
        .map(|s| s.id)
        .collect()
}

/// The preset whose source set is exactly `ids`, or `None` for a hand-picked
/// combination. Keeps `news_mode` from claiming a mode the user is not on.
fn mode_matching(ids: &[&'static str]) -> Option<RunMode> {
    let wanted: HashSet<&str> = ids.iter().copied().collect();
    PRESETS.iter().find_map(|p| {
        (p.source_ids.iter().copied().collect::<HashSet<_>>() == wanted).then_some(p.mode)
    })
}

/// Cycle to the next news run mode. `None` — a hand-picked set — restarts the cycle
/// at the first preset.
fn next_news_mode(mode: Option<RunMode>) -> RunMode {
    let modes = tui_modes();
    mode.and_then(|m| modes.iter().position(|x| *x == m))
        .map_or(modes[0], |i| modes[(i + 1) % modes.len()])
}

/// Cycle to the other calendar provider.
fn next_calendar_source(src: CalendarSource) -> CalendarSource {
    match src {
        CalendarSource::Investing => CalendarSource::Wallstreetcn,
        CalendarSource::Wallstreetcn => CalendarSource::Investing,
    }
}

struct NewsSession {
    poller: Poller,
    history: Vec<NewsItem>,
}
impl NewsSession {
    fn new(backfill: u64) -> Self {
        let ids: Vec<_> = all_source_specs().iter().map(|s| s.id).collect();
        let mut poller = Poller::new().backfill(backfill);
        // The Live timer supplies the global interval. Manual refresh also obeys provider floors.
        for (source, floor) in sources_for_ids(&ids, Duration::ZERO) {
            poller = poller.with_source(source, floor);
        }
        Self {
            poller,
            history: vec![],
        }
    }
    async fn refresh(&mut self, ids: &[&str], generation: u64) -> RefreshResult {
        let mut fresh = self.poller.poll_due(ids).await;
        fresh.append(&mut self.history);
        fresh.sort_by_key(|n| std::cmp::Reverse(n.timestamp));
        let mut keys = std::collections::HashSet::new();
        fresh.retain(|n| keys.insert((n.source, n.id.clone())));
        fresh.truncate(MAX_NEWS);
        self.history = fresh;
        let mut recent = crate::headlines::Recent::default();
        let mut news = vec![];
        let mut also_reported = std::collections::HashMap::new();
        // Keep the first publication as the representative when another feed repeats it.
        for n in self
            .history
            .iter()
            .rev()
            .filter(|n| ids.contains(&n.source))
        {
            if let Some(key) = recent.duplicate_of(n) {
                let sources = also_reported.entry(key).or_insert_with(Vec::new);
                if !sources.contains(&n.source) {
                    sources.push(n.source);
                }
            } else {
                news.push(n.clone());
            }
        }
        news.reverse();
        let health: Health = self
            .poller
            .health()
            .filter(|(id, _)| ids.contains(id))
            .map(|(id, h)| (id, h.clone()))
            .collect();
        let errors: Vec<_> = health
            .iter()
            .filter_map(|(id, h)| h.error.as_ref().map(|e| format!("[{id}] {e}")))
            .collect();
        RefreshResult {
            also_reported,
            health,
            generation,
            news,
            news_error: (!errors.is_empty()).then(|| errors.join("; ")),
        }
    }
}

/// Perform the effects a reducer asked for. Returns `true` to quit.
fn perform(app: &mut App, cmds: Vec<Command>) -> bool {
    let mut quit = false;
    for cmd in cmds {
        match cmd {
            Command::Refresh => app.refresh(),
            Command::LoadDetail => app.load_detail(),
            Command::CheckLlm => app.check_llm(),
            Command::Speak(text) => say(&text, app.rc.rate, &app.rc.voice),
            Command::Persist { news, calendar } => app.persist(&news, calendar),
            Command::Quit => {
                app.shutdown();
                // Stop any in-flight / queued speech so quitting the TUI doesn't
                // keep reading news aloud in the background.
                app.handle.block_on(say_stop());
                quit = true;
            }
        }
    }
    quit
}

/// Enter the TUI. Restores the terminal on the way out (including on error).
/// `config_path` is the config file whose `[tui]` section records the chosen data
/// sources.
pub fn run(rc: &RuntimeConfig, config_path: &str) -> io::Result<()> {
    let handle = Handle::current();
    let (tx, rx) = mpsc::channel();
    let app = Arc::new(Mutex::new(App::new(
        rc.clone(),
        config_path.to_string(),
        handle,
        tx,
        Instant::now(),
    )));

    let mut terminal = ratatui::init();
    let result = (|| {
        // First frame: show "Refreshing…" while the initial load runs.
        {
            let guard = app.lock().unwrap();
            terminal.draw(|f| draw::draw(f, &guard))?;
        }
        perform(
            &mut app.lock().unwrap(),
            vec![Command::Refresh, Command::CheckLlm],
        );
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
            let cmds = guard.reduce(TuiEvent::Ui(ev));
            if perform(&mut guard, cmds) {
                return Ok(());
            }
        }

        {
            let mut guard = app.lock().unwrap();
            // The terminal's size is the loop's to know, not the reducer's.
            guard.page = crossterm::terminal::size()
                .map(|(_, rows)| (rows as i64 / 2).max(1))
                .unwrap_or(DEFAULT_PAGE);
            let cmds = guard.reduce(TuiEvent::Tick(Instant::now()));
            if perform(&mut guard, cmds) {
                return Ok(());
            }
            terminal.draw(|f| draw::draw(f, &guard))?;
        }

        if event::poll(Duration::from_millis(100))? {
            // Resize is handled implicitly by ratatui on the next draw.
            if let Event::Key(k) = event::read()? {
                let mut guard = app.lock().unwrap();
                let cmds = guard.reduce(TuiEvent::Key(k));
                if perform(&mut guard, cmds) {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn key(code: KeyCode) -> TuiEvent {
        TuiEvent::Key(KeyEvent::new(code, crossterm::event::KeyModifiers::NONE))
    }

    fn at(secs: i64) -> Option<chrono::DateTime<Utc>> {
        Utc.timestamp_opt(1_800_000_000 + secs, 0).single()
    }

    fn item(id: &str, source: &'static str, secs: i64) -> NewsItem {
        NewsItem {
            id: id.into(),
            source,
            content: format!("body {id}"),
            title: None,
            timestamp: at(secs),
            url: None,
        }
    }

    fn refreshed(items: Vec<NewsItem>) -> TuiEvent {
        TuiEvent::Ui(UiEvent::Refreshed(RefreshResult {
            health: vec![],
            also_reported: Default::default(),
            news: items,
            news_error: None,
            generation: 0,
        }))
    }

    #[tokio::test]
    async fn repeated_story_keeps_both_sources_across_refreshes() {
        let mut session = NewsSession {
            poller: Poller::new(),
            history: vec![item("1", "sina", 10), item("1", "jin10", 12)],
        };
        let result = session.refresh(&["sina", "jin10"], 1).await;
        assert_eq!(result.news.len(), 1);
        assert_eq!(result.news[0].source, "sina");
        assert_eq!(result.also_reported["sina:1"], ["jin10"]);
        let result = session.refresh(&["jin10"], 2).await;
        assert_eq!(result.news[0].source, "jin10");
    }
    #[tokio::test]
    async fn manual_requests_coalesce_and_skip_the_superseded_batch() {
        let mut app = App::for_test(Instant::now());
        app.news_busy = true;
        app.refresh();
        app.refresh();
        assert_eq!(
            app.reduce(refreshed(vec![item("old", "sina", 1)])),
            vec![Command::Refresh]
        );
        assert!(app.news.items().is_empty() && !app.news_busy && !app.pending_refresh);
    }
    #[tokio::test]
    async fn late_refresh_and_status_cannot_override_current_selection() {
        let mut app = App::for_test(Instant::now());
        app.generation = 1;
        app.refreshing = true;
        app.reduce(refreshed(vec![item("old", "sina", 0)]));
        app.reduce(TuiEvent::Ui(UiEvent::Status(0, "old".into())));
        assert!(app.news.items().is_empty() && app.refreshing && app.status.is_none());
    }
    #[tokio::test]
    async fn source_health_overlay_and_translation_render_offline() {
        let mut app = populated();
        app.lang = Lang::En;
        app.health = vec![(
            "sina",
            adaq_news::poller::SourceHealth {
                failures: 1,
                error: Some("offline".into()),
                ..Default::default()
            },
        )];
        app.reduce(key(KeyCode::Char('H')));
        let screen = render(&app, 120, 24);
        assert!(screen.contains("FAIL") && screen.contains("offline"));
        app.reduce(key(KeyCode::Esc));
        app.translate_on = true;
        app.details.detail.item_id = Some(item_key(app.news.selected_item().unwrap()));
        app.details.detail.translation = Some("translated headline".into());
        assert!(render(&app, 120, 24).contains("translated headline"));
        assert_ne!(
            item_key(&item("1", "sina", 1)),
            item_key(&item("1", "google", 1))
        );
    }
    #[tokio::test]
    async fn a_refresh_selects_the_newest_and_asks_for_its_detail() {
        let mut app = App::for_test(Instant::now());
        let cmds = app.reduce(refreshed(vec![
            item("old", "sina", 100),
            item("new", "eastmoney", 500),
        ]));
        assert_eq!(cmds, vec![Command::LoadDetail]);
        assert_eq!(app.news.selected_item().unwrap().id, "new", "newest first");
        assert!(!app.refreshing);
    }

    #[tokio::test]
    async fn a_refresh_only_re_reads_news_it_has_not_read_yet() {
        let mut app = App::for_test(Instant::now());
        app.reduce(refreshed(vec![item("a", "sina", 1)]));
        assert!(app.auto_speak, "fresh news with speech on is read aloud");

        // An unchanged refresh must not queue the same item again.
        app.auto_speak = false;
        app.reduce(refreshed(vec![item("a", "sina", 1)]));
        assert!(!app.auto_speak);

        app.reduce(refreshed(vec![item("a", "sina", 1), item("b", "sina", 9)]));
        assert!(app.auto_speak, "a newer headline is read");
    }

    #[tokio::test]
    async fn scrolling_news_moves_the_detail_pane_but_the_calendar_does_not() {
        let mut app = App::for_test(Instant::now());
        app.reduce(refreshed(vec![item("a", "sina", 2), item("b", "sina", 1)]));
        app.tab = Tab::News;
        assert_eq!(
            app.reduce(key(KeyCode::Char('j'))),
            vec![Command::LoadDetail]
        );
        assert_eq!(app.news.selected(), Some(1));
        // Already at the bottom: the cursor is clamped, so nothing reloads.
        assert_eq!(app.reduce(key(KeyCode::Char('j'))), vec![]);

        app.tab = Tab::Calendar;
        assert_eq!(app.reduce(key(KeyCode::Char('j'))), vec![]);
    }

    #[tokio::test]
    async fn n_restarts_the_cycle_after_a_hand_picked_set_instead_of_resuming_a_mode() {
        let mut app = App::for_test(Instant::now());
        assert_eq!(
            app.news_mode,
            mode_matching(&app.news_sources.clone()),
            "the config default is on a preset"
        );

        // A combination that is no preset.
        app.news_sources = vec!["eastmoney", "google"];
        app.news_mode = mode_matching(&app.news_sources);
        assert_eq!(app.news_mode, None, "that pair is no preset");

        app.reduce(key(KeyCode::Char('n')));
        assert_eq!(
            app.news_sources,
            ids_for_mode(tui_modes()[0]),
            "`n` resumed the cycle from a preset the user was never on"
        );
    }

    #[tokio::test]
    async fn applying_the_picker_persists_and_refreshes_in_that_order() {
        let mut app = App::for_test(Instant::now());
        app.reduce(key(KeyCode::Char('f')));
        assert!(app.picker.is_open());
        app.reduce(key(KeyCode::Char(' '))); // toggle the row under the cursor
        let cmds = app.reduce(key(KeyCode::Enter));

        assert!(
            matches!(cmds[0], Command::Persist { .. }),
            "the choice must be written before it is used: {cmds:?}"
        );
        assert_eq!(cmds[1], Command::Refresh);
        assert!(!app.picker.is_open());
        assert_eq!(app.news_mode, mode_matching(&app.news_sources));
    }

    #[tokio::test]
    async fn recommended_news_is_a_preview_and_preserves_the_calendar() {
        let mut app = App::for_test(Instant::now());
        app.news_sources = vec!["eastmoney", "financialjuice"];
        app.calendar_source = CalendarSource::Wallstreetcn;
        for apply in [false, true] {
            app.reduce(key(KeyCode::Char('f')));
            assert!(app.reduce(key(KeyCode::Char('d'))).is_empty());
            assert_eq!(app.picker.news_selection(), ids_for_mode(RunMode::Live));
            assert_eq!(app.picker.calendar_sel(), CalendarSource::Wallstreetcn);
            assert_eq!(app.news_sources, ["eastmoney", "financialjuice"]);
            if apply {
                let commands = app.reduce(key(KeyCode::Enter));
                assert_eq!(
                    commands,
                    vec![
                        Command::Persist {
                            news: ids_for_mode(RunMode::Live).to_vec(),
                            calendar: "wallstreetcn"
                        },
                        Command::Refresh
                    ]
                );
                assert_eq!(app.news_mode, Some(RunMode::Live));
            } else {
                assert!(app.reduce(key(KeyCode::Esc)).is_empty());
                assert_eq!(app.news_sources, ["eastmoney", "financialjuice"]);
            }
        }
    }

    #[tokio::test]
    async fn esc_from_the_picker_applies_nothing_and_persists_nothing() {
        let mut app = App::for_test(Instant::now());
        let before = app.news_sources.clone();
        app.reduce(key(KeyCode::Char('f')));
        app.reduce(key(KeyCode::Char(' ')));
        assert_eq!(app.reduce(key(KeyCode::Esc)), vec![]);
        assert_eq!(app.news_sources, before, "the working copy was discarded");
    }

    #[tokio::test]
    async fn a_stale_status_cannot_resurrect_the_progress_line() {
        let mut app = App::for_test(Instant::now());
        app.reduce(TuiEvent::Ui(UiEvent::Status(
            0,
            "获取 金十数据 数据…".into(),
        )));
        assert_eq!(app.status, None, "the refresh already finished");
        app.refreshing = true;
        app.reduce(TuiEvent::Ui(UiEvent::Status(
            0,
            "获取 金十数据 数据…".into(),
        )));
        assert!(app.status.is_some());
    }

    #[tokio::test]
    async fn a_detail_result_for_a_different_item_is_cached_but_not_read_aloud() {
        let mut app = App::for_test(Instant::now());
        app.reduce(refreshed(vec![item("a", "sina", 2), item("b", "sina", 1)]));
        // The user moves on to "b" while "a" is still being analysed.
        app.reduce(key(KeyCode::Char('j')));
        assert_eq!(app.news.selected_item().unwrap().id, "b");

        let cmds = app.reduce(TuiEvent::Ui(UiEvent::DetailReady {
            item_id: "sina:a".into(),
            translation: None,
            analysis: Some("分析".into()),
        }));
        assert!(cmds.is_empty(), "reading a stale item aloud is wrong");
        assert!(
            app.details.cached("sina:a").is_some(),
            "the work is still worth keeping"
        );
    }

    #[tokio::test]
    async fn live_mode_refreshes_on_the_interval_and_only_once_at_a_time() {
        let mut app = App::for_test(Instant::now());
        app.rc.interval = 10;
        let t0 = Instant::now();
        app.last_refresh = t0;
        assert!(
            app.reduce(TuiEvent::Tick(t0 + Duration::from_secs(4)))
                .is_empty()
        );
        assert_eq!(
            app.reduce(TuiEvent::Tick(t0 + Duration::from_secs(11))),
            vec![Command::Refresh]
        );
        // A refresh is in flight now; a later tick must not stack another.
        assert!(
            app.reduce(TuiEvent::Tick(t0 + Duration::from_secs(30)))
                .is_empty()
        );
        app.live_on = false;
        app.refreshing = false;
        assert!(
            app.reduce(TuiEvent::Tick(t0 + Duration::from_secs(999)))
                .is_empty()
        );
    }

    #[tokio::test]
    async fn the_help_overlay_owns_the_keyboard() {
        let mut app = App::for_test(Instant::now());
        app.reduce(refreshed(vec![item("a", "sina", 1), item("b", "sina", 2)]));
        app.reduce(key(KeyCode::Char('h')));
        assert!(app.help_open);
        // `j` must scroll nothing while help is up, and `q` still quits.
        assert!(app.reduce(key(KeyCode::Char('j'))).is_empty());
        assert_eq!(app.news.selected(), Some(0));
        assert!(app.reduce(key(KeyCode::Char('h'))).is_empty());
        assert!(!app.help_open);
    }

    #[tokio::test]
    async fn language_switch_changes_chrome_not_the_data_sources() {
        let mut app = App::for_test(Instant::now());
        let before = app.news_sources.clone();
        let lang = app.lang;
        app.reduce(key(KeyCode::Char('l')));
        assert_eq!(app.lang, lang.toggled());
        assert_eq!(
            app.news_sources, before,
            "sources are picked, not derived from language"
        );
    }

    #[tokio::test]
    async fn a_blocked_analysis_backend_disables_it_and_warns() {
        let mut app = App::for_test(Instant::now());
        assert!(app.analysis_on);
        let cmds = app.reduce(TuiEvent::Ui(UiEvent::LlmCheck { available: false }));
        assert!(!app.analysis_on);
        assert!(app.msg.is_some());
        assert_eq!(cmds, vec![Command::LoadDetail]);
    }

    #[tokio::test]
    async fn reading_an_item_uses_the_pane_only_when_it_matches() {
        let mut app = App::for_test(Instant::now());
        app.analysis_on = true;
        // Newest-first, so index 0 is "new" and index 1 is "old".
        app.reduce(refreshed(vec![
            item("old", "sina", 1),
            item("new", "sina", 9),
        ]));
        assert_eq!(app.news.selected_item().unwrap().id, "new");
        // The pane still belongs to "old" while the cursor is on "new": reading
        // aloud must not surface the previous item's analysis.
        app.details.detail.begin(
            "sina:old",
            None,
            false,
            true,
            enrichment::Plan {
                translate: false,
                analyze: true,
            },
        );
        app.details.detail.analysis = Some("分析旧闻".into());
        let cmds = app.read_selected();
        assert_eq!(cmds, vec![Command::Speak("body new".into())]);

        // Once the pane catches up to the selection, its text is what gets read.
        app.details.detail.begin(
            "sina:new",
            None,
            false,
            true,
            enrichment::Plan {
                translate: false,
                analyze: true,
            },
        );
        app.details.detail.analysis = Some("分析新闻".into());
        assert_eq!(app.read_selected(), vec![Command::Speak("分析新闻".into())]);
    }

    #[test]
    fn persisted_sources_ignore_ids_the_registry_no_longer_knows() {
        let stored: Vec<String> = vec!["sina".into(), "from_a_future_release".into()];
        assert_eq!(persisted_sources(Some(&stored)), vec!["sina"]);
        assert!(persisted_sources(None).is_empty());
        // All-unknown falls back to the language default rather than fetching
        // nothing, which the caller decides from an empty result.
        assert!(persisted_sources(Some(&["gone".to_string()])).is_empty());
    }

    #[test]
    fn mode_matching_recognises_every_distinct_preset() {
        for mode in RunMode::ALL {
            // `Once` polls Live's source set and differs only in whether the loop
            // runs, so a set can legitimately name two modes; the picker resolves
            // to the looping one.
            let expected = if mode == RunMode::Once {
                RunMode::Live
            } else {
                mode
            };
            assert_eq!(
                mode_matching(ids_for_mode(expected)),
                Some(expected),
                "{expected:?} should recognise its own source set"
            );
        }
        assert_eq!(mode_matching(&[]), None);
        assert_eq!(mode_matching(&["sina", "jin10"]), None);
    }

    #[test]
    fn news_mode_cycles_through_every_mode_once() {
        let modes = tui_modes();
        let mut mode = next_news_mode(None);
        assert_eq!(mode, modes[0], "an unpicked set restarts the cycle");
        let seen: Vec<RunMode> = (0..modes.len())
            .map(|_| {
                mode = next_news_mode(Some(mode));
                mode
            })
            .collect();
        assert_eq!(seen[modes.len() - 1], modes[0], "and wraps back");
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

    /// Render the real UI off-screen: `TestBackend` runs the same layout code a
    /// terminal would, and this flattens the buffer back to plain text. So a test
    /// can assert what the user sees — including that `draw` only reads `App`.
    fn render(app: &App, width: u16, height: u16) -> String {
        use ratatui::backend::TestBackend;
        let mut terminal = ratatui::Terminal::new(TestBackend::new(width, height))
            .expect("test backend initializes");
        terminal
            .draw(|f| draw::draw(f, app))
            .expect("render to the test backend");
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn populated() -> App {
        let mut app = App::for_test(Instant::now());
        app.tab = Tab::News;
        app.reduce(refreshed(vec![
            item("n1", "eastmoney", 900),
            item("n2", "sina", 100),
        ]));
        app.reduce(TuiEvent::Ui(UiEvent::Calendar(
            0,
            Ok(adaq_news::calendar::CalendarFetch {
                events: vec![CalendarEvent {
                    time: chrono::DateTime::from_timestamp(1_800_000_600, 0).unwrap(),
                    country: "中国".into(),
                    currency: "CNY".into(),
                    importance: 3,
                    title: "LPR 报价".into(),
                    actual: None,
                    forecast: Some("3.00".into()),
                    previous: Some("3.10".into()),
                    source: "wallstreetcn",
                }],
                served: CalendarSource::Wallstreetcn,
                fell_back: false,
            }),
        )));
        app
    }

    #[tokio::test]
    async fn the_news_page_renders_items_with_their_source_tags() {
        let screen = render(&populated(), 100, 24);
        assert!(screen.contains("[EMD]"), "source tag missing:\n{screen}");
        assert!(screen.contains("body n1"), "news body missing:\n{screen}");
    }

    #[tokio::test]
    async fn the_calendar_page_renders_the_event_row() {
        let mut app = populated();
        app.tab = Tab::Calendar;
        let screen = render(&app, 100, 24);
        assert!(screen.contains("LPR"), "event title missing:\n{screen}");
        assert!(screen.contains('★'), "importance marker missing");
    }

    #[tokio::test]
    async fn the_help_overlay_lists_the_bindings() {
        let mut app = populated();
        app.reduce(key(KeyCode::Char('h')));
        let screen = render(&app, 100, 30);
        assert!(screen.contains("Cycle news source"), "help text missing");
    }

    #[tokio::test]
    async fn the_picker_lists_every_registered_source() {
        let mut app = populated();
        app.reduce(key(KeyCode::Char('f')));
        let screen = render(&app, 100, 30);
        assert!(screen.contains("Data Source") || screen.contains("数据源"));
        assert!(
            screen.contains("[THS]") || screen.contains("同花顺"),
            "picker rows missing"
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

    #[tokio::test]
    async fn the_c_key_replaces_the_table_so_its_cursor_cannot_point_off_list() {
        let mut app = App::for_test(Instant::now());
        app.reduce(refreshed(vec![]));
        app.tab = Tab::Calendar;
        app.reduce(key(KeyCode::Char('c')));
        assert_eq!(
            app.calendar.served(),
            app.calendar_source,
            "the status bar and the provider asked for must agree"
        );
        assert_eq!(app.reduce(key(KeyCode::Char('j'))), vec![]);
    }
}
