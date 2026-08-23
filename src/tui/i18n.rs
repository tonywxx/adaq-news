//! TUI interface strings, in English (default) and 简体中文.
//!
//! The TUI chrome (tabs, columns, help, footer, status) is localized; news and
//! calendar content is shown exactly as the source provides it.

use adaq_news::RunMode;
use adaq_news::sources::registry;

/// The active interface language.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    /// English (default).
    En,
    /// 简体中文.
    Zh,
}

impl Lang {
    /// The language the app starts with (English).
    pub fn default_lang() -> Self {
        Self::En
    }

    /// Toggle between the two supported languages.
    pub fn toggled(self) -> Self {
        match self {
            Self::En => Self::Zh,
            Self::Zh => Self::En,
        }
    }

    /// Parse a `[tui].default_language` string. Accepts `en` / `english` /
    /// `英文` (or anything starting with `en`) for English, and `zh` / `chinese`
    /// / `中文` (or anything starting with `zh`) for Chinese. Returns `None` for
    /// unknown values so the caller can fall back to the built-in default.
    pub fn parse(s: &str) -> Option<Self> {
        let lower = s.trim().to_ascii_lowercase();
        if lower.starts_with("en") || lower.contains("english") || lower == "英文" {
            Some(Self::En)
        } else if lower.starts_with("zh") || lower.contains("chinese") || lower == "中文" {
            Some(Self::Zh)
        } else {
            None
        }
    }

    /// The news source ids that pair with this language. English shows the
    /// English sources only; Chinese shows everything.
    pub fn default_news_sources(self) -> Vec<&'static str> {
        match self {
            Self::En => registry::ids_for_mode(RunMode::En),
            Self::Zh => registry::ids_for_mode(RunMode::Live),
        }
    }

    /// The calendar source that pairs with this language. English uses
    /// Investing.com; Chinese uses Wall Street CN (the reliable, no-Challenge
    /// source).
    pub fn default_calendar_source(self) -> adaq_news::CalendarSource {
        match self {
            Self::En => adaq_news::CalendarSource::Investing,
            Self::Zh => adaq_news::CalendarSource::Wallstreetcn,
        }
    }
}

/// All localized strings for one language.
pub struct I18n {
    pub title: &'static str,
    pub tab_home: &'static str,
    pub tab_calendar: &'static str,
    pub tab_news: &'static str,
    /// Short language tag shown in the header.
    pub lang_label: &'static str,
    // Clock labels (timezone tags shown in the header).
    pub clk_ny: &'static str,
    pub clk_bj: &'static str,
    pub clk_local: &'static str,
    /// Hint shown in the top-right corner: pressing `h` toggles help.
    pub help_hint: &'static str,
    // Calendar table columns.
    pub col_time: &'static str,
    pub col_region: &'static str,
    pub col_event: &'static str,
    pub col_imp: &'static str,
    pub col_actual: &'static str,
    pub col_forecast: &'static str,
    pub col_previous: &'static str,
    // News detail pane.
    pub detail_title: &'static str,
    pub detail_source: &'static str,
    pub detail_time: &'static str,
    pub detail_url: &'static str,
    pub detail_analysis: &'static str,
    pub loading: &'static str,
    // Status / messages.
    pub refreshing: &'static str,
    /// Progress template shown in the status bar while a refresh is in flight.
    /// The `{}` is replaced with the data source's display name, e.g.
    /// "获取 FinancialJuice 数据…" / "Fetching FinancialJuice data…".
    pub fetching_source: &'static str,
    /// Shown in the status bar while the calendar is being fetched.
    pub fetching_calendar: &'static str,
    pub no_news: &'static str,
    pub no_calendar: &'static str,
    pub news_error_prefix: &'static str,
    pub calendar_error_prefix: &'static str,
    /// Shown when Investing.com is blocked and Wallstreetcn was used instead.
    pub fallback_notice: &'static str,
    /// Shown in the status bar when the configured LLM model is unusable and
    /// analysis was automatically disabled.
    pub llm_unavailable: &'static str,
    /// Shown in the status bar when Live (auto-refresh) is paused.
    pub lbl_paused: &'static str,
    // Toggle labels.
    pub on: &'static str,
    pub off: &'static str,
    pub lbl_analysis: &'static str,
    pub lbl_translate: &'static str,
    pub lbl_speech: &'static str,
    pub lbl_live: &'static str,
    pub lbl_news_src: &'static str,
    pub lbl_cal_src: &'static str,
    // Help overlay.
    pub help_title: &'static str,
    /// Title of the data-source picker popup.
    pub picker_title: &'static str,
    /// Each entry is `(key, description)` so the overlay can render an aligned
    /// two-column keybinding list.
    pub help_lines: &'static [(&'static str, &'static str)],
}

/// Look up the strings for `lang`.
pub fn for_lang(lang: Lang) -> I18n {
    match lang {
        Lang::En => I18n {
            title: "adaq-news",
            tab_home: "Home",
            tab_calendar: "Calendar",
            tab_news: "News",
            lang_label: "EN",
            clk_ny: "NY",
            clk_bj: "BJ",
            clk_local: "Local",
            help_hint: "help",
            col_time: "Time",
            col_region: "Region",
            col_event: "Event",
            col_imp: "Imp",
            col_actual: "Actual",
            col_forecast: "Forecast",
            col_previous: "Previous",
            detail_title: "Detail",
            detail_source: "Source",
            detail_time: "Time",
            detail_url: "URL",
            detail_analysis: "Analysis",
            loading: "…",
            refreshing: "Refreshing…",
            fetching_source: "Fetching {} data…",
            fetching_calendar: "Fetching calendar data…",
            no_news: "No news items.",
            no_calendar: "No calendar events.",
            news_error_prefix: "News fetch error:",
            calendar_error_prefix: "Calendar fetch error:",
            fallback_notice: "Investing.com blocked; showing Wallstreetcn data.",
            llm_unavailable: "Analysis model unavailable; analysis disabled.",
            lbl_paused: "Paused (p to resume)",
            on: "on",
            off: "off",
            lbl_analysis: "analyze",
            lbl_translate: "translate",
            lbl_speech: "speak",
            lbl_live: "live",
            lbl_news_src: "news",
            lbl_cal_src: "cal",
            help_title: "Keybindings",
            picker_title: "Data Source",
            help_lines: &[
                ("q / Esc", "Quit (Esc closes this help first)"),
                ("Tab / ← →", "Switch tab (Home / News / Calendar)"),
                ("l", "Toggle language (EN / 中文)"),
                ("h", "Toggle this help (hint shown top-right)"),
                ("r", "Refresh data"),
                ("p", "Pause / resume auto-refresh (Live)"),
                ("a", "Toggle AI analysis"),
                ("t", "Toggle translation"),
                ("s", "Toggle speech (TTS)"),
                ("f", "Pick data source (Space toggle, Enter apply)"),
                ("n", "Cycle news source"),
                ("c", "Cycle calendar source"),
                ("j / k / ↑ / ↓", "Scroll up / down"),
                ("PgUp / PgDn", "Scroll page"),
                ("g / G", "Scroll to top / bottom"),
                ("Enter / Space", "Speak selected item (when speech is on)"),
            ],
        },
        Lang::Zh => I18n {
            title: "adaq-news",
            tab_home: "首页",
            tab_calendar: "财经日历",
            tab_news: "新闻",
            lang_label: "中文",
            clk_ny: "纽约",
            clk_bj: "北京",
            clk_local: "本地",
            help_hint: "帮助",
            col_time: "时间",
            col_region: "地区",
            col_event: "事件",
            col_imp: "重要",
            col_actual: "实际",
            col_forecast: "预测",
            col_previous: "前值",
            detail_title: "详情",
            detail_source: "来源",
            detail_time: "时间",
            detail_url: "链接",
            detail_analysis: "分析",
            loading: "加载中…",
            refreshing: "刷新中…",
            fetching_source: "获取 {} 数据…",
            fetching_calendar: "获取日历数据…",
            no_news: "暂无新闻。",
            no_calendar: "暂无日历事件。",
            news_error_prefix: "新闻获取失败：",
            calendar_error_prefix: "日历获取失败：",
            fallback_notice: "Investing.com 被拦截，已改用华尔街见闻数据。",
            llm_unavailable: "分析模型不可用，已自动关闭分析。",
            lbl_paused: "已暂停 (p 继续)",
            on: "开",
            off: "关",
            lbl_analysis: "分析",
            lbl_translate: "翻译",
            lbl_speech: "朗读",
            lbl_live: "实时",
            lbl_news_src: "新闻源",
            lbl_cal_src: "日历源",
            help_title: "快捷键",
            picker_title: "数据源",
            help_lines: &[
                ("q / Esc", "退出（Esc 先关闭帮助）"),
                ("Tab / ← →", "切换标签页（首页 / 新闻 / 财经日历）"),
                ("l", "切换语言（英文 / 中文）"),
                ("h", "打开 / 关闭帮助（提示在右上角）"),
                ("r", "刷新数据"),
                ("p", "暂停 / 继续自动刷新（实时 Live）"),
                ("a", "分析开关"),
                ("t", "翻译开关"),
                ("s", "朗读（TTS）开关"),
                ("f", "选择数据源（空格切换，回车应用）"),
                ("n", "切换新闻源"),
                ("c", "切换日历源"),
                ("j / k / ↑ / ↓", "上 / 下滚动"),
                ("PgUp / PgDn", "翻页"),
                ("g / G", "顶部 / 底部"),
                ("Enter / 空格", "朗读选中项（朗读开启时）"),
            ],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_toggles_between_en_and_zh() {
        assert_eq!(Lang::default_lang(), Lang::En);
        assert_eq!(Lang::En.toggled(), Lang::Zh);
        assert_eq!(Lang::Zh.toggled(), Lang::En);
    }

    #[test]
    fn lang_parses_known_and_unknown() {
        assert_eq!(Lang::parse("en"), Some(Lang::En));
        assert_eq!(Lang::parse("english"), Some(Lang::En));
        assert_eq!(Lang::parse("zh"), Some(Lang::Zh));
        assert_eq!(Lang::parse("中文"), Some(Lang::Zh));
        // Unknown strings do not resolve (caller falls back to the default).
        assert_eq!(Lang::parse("français"), None);
    }

    #[test]
    fn lang_carries_matching_data_sources() {
        // English pairs with the English news sources and Investing.com.
        assert_eq!(
            Lang::En.default_news_sources(),
            registry::ids_for_mode(RunMode::En)
        );
        assert_eq!(
            Lang::En.default_calendar_source(),
            adaq_news::CalendarSource::Investing
        );
        // Chinese pairs with all news sources (live) and Wall Street CN.
        assert_eq!(
            Lang::Zh.default_news_sources(),
            registry::ids_for_mode(RunMode::Live)
        );
        assert_eq!(
            Lang::Zh.default_calendar_source(),
            adaq_news::CalendarSource::Wallstreetcn
        );
    }

    #[test]
    fn all_strings_present_in_both_languages() {
        for lang in [Lang::En, Lang::Zh] {
            let s = for_lang(lang);
            // Every field must be non-empty so the UI never shows a blank label.
            assert!(!s.title.is_empty());
            assert!(!s.tab_home.is_empty());
            assert!(!s.tab_calendar.is_empty());
            assert!(!s.tab_news.is_empty());
            assert!(!s.lang_label.is_empty());
            assert!(!s.clk_ny.is_empty());
            assert!(!s.clk_bj.is_empty());
            assert!(!s.clk_local.is_empty());
            assert!(!s.help_hint.is_empty());
            assert!(!s.col_time.is_empty());
            assert!(!s.col_region.is_empty());
            assert!(!s.col_event.is_empty());
            assert!(!s.col_imp.is_empty());
            assert!(!s.col_actual.is_empty());
            assert!(!s.col_forecast.is_empty());
            assert!(!s.col_previous.is_empty());
            assert!(!s.detail_title.is_empty());
            assert!(!s.detail_source.is_empty());
            assert!(!s.detail_time.is_empty());
            assert!(!s.detail_url.is_empty());
            assert!(!s.detail_analysis.is_empty());
            assert!(!s.loading.is_empty());
            assert!(!s.refreshing.is_empty());
            assert!(!s.fetching_source.is_empty());
            assert!(!s.fetching_calendar.is_empty());
            assert!(!s.no_news.is_empty());
            assert!(!s.no_calendar.is_empty());
            assert!(!s.news_error_prefix.is_empty());
            assert!(!s.calendar_error_prefix.is_empty());
            assert!(!s.fallback_notice.is_empty());
            assert!(!s.llm_unavailable.is_empty());
            assert!(!s.lbl_paused.is_empty());
            assert!(!s.on.is_empty());
            assert!(!s.off.is_empty());
            assert!(!s.lbl_analysis.is_empty());
            assert!(!s.lbl_translate.is_empty());
            assert!(!s.lbl_speech.is_empty());
            assert!(!s.lbl_live.is_empty());
            assert!(!s.lbl_news_src.is_empty());
            assert!(!s.lbl_cal_src.is_empty());
            assert!(!s.help_title.is_empty());
            assert!(!s.picker_title.is_empty());
            assert!(!s.help_lines.is_empty());
        }
    }

    #[test]
    fn mode_labels_are_non_empty() {
        // RunMode variants back the `n` preset cycle; ensure each resolves to a
        // non-empty id set so the cycle never produces an empty selection.
        for mode in [
            RunMode::Live,
            RunMode::Cls,
            RunMode::Em,
            RunMode::Fj,
            RunMode::Gn,
            RunMode::Yahoo,
            RunMode::En,
            RunMode::Jin10,
            RunMode::Sina,
            RunMode::Tonghuashun,
            RunMode::Once,
        ] {
            assert!(!registry::ids_for_mode(mode).is_empty(), "{mode:?}");
        }
    }
}
