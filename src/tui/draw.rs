//! Rendering for the TUI: header (clocks + tabs + toggles + status), the Home
//! dashboard, the dedicated News / Calendar pages, and the help overlay.

use chrono::{Local, Utc};
use chrono_tz::{America, Asia};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, Paragraph, Row, Table, Tabs, Wrap};

use super::i18n::{self, I18n};
use super::{App, PickerItem, Tab, picker_items};
use adaq_news::sources::registry::source_display;

pub fn draw(f: &mut Frame, app: &mut App) {
    let i18n = i18n::for_lang(app.lang);
    let chunks = Layout::vertical([
        // Single-line header (2 lines of border + 1 content row).
        Constraint::Length(3),
        Constraint::Min(0),
        // Thin status bar (refreshing / error feedback), not key hints.
        Constraint::Length(1),
    ])
    .split(f.area());

    draw_header(f, chunks[0], app, &i18n);
    match app.tab {
        Tab::Home => draw_home(f, chunks[1], app, &i18n),
        Tab::News => draw_news(f, chunks[1], app, &i18n),
        Tab::Calendar => draw_calendar(f, chunks[1], app, &i18n, true),
    }
    draw_status(f, chunks[2], app, &i18n);

    if app.help_open {
        draw_help(f, &i18n);
    }
    if app.picker_open {
        draw_picker(f, app, &i18n);
    }
}

/// A live "NY / Beijing / Local" clock line for the header.
fn clock_line(i18n: &I18n) -> String {
    let now = Utc::now();
    let ny = now.with_timezone(&America::New_York);
    let bj = now.with_timezone(&Asia::Shanghai);
    let local = Local::now();
    format!(
        "{} {}  {} {}  {} {}",
        i18n.clk_ny,
        ny.format("%m-%d %H:%M:%S"),
        i18n.clk_bj,
        bj.format("%m-%d %H:%M:%S"),
        i18n.clk_local,
        local.format("%m-%d %H:%M:%S"),
    )
}

fn draw_header(f: &mut Frame, area: Rect, app: &App, i18n: &I18n) {
    // Versioned title sits in the top-right corner of the frame's border.
    let block = Block::bordered().title_top(
        Line::from(format!("{} v{}", i18n.title, env!("CARGO_PKG_VERSION")))
            .alignment(Alignment::Right),
    );
    let inner = block.inner(area);
    f.render_widget(block, area);

    // Single content row: clocks (left) and the tab strip (right). The
    // analysis/translate/etc. toggles and the `h` hint now live in the bottom
    // status bar.
    let row = Layout::horizontal([Constraint::Min(0), Constraint::Length(26)]).split(inner);

    // Clocks (left).
    f.render_widget(Paragraph::new(clock_line(i18n)), row[0]);

    // Tab strip (Home / News / Calendar), right-aligned under the version.
    let tab_idx = match app.tab {
        Tab::Home => 0,
        Tab::News => 1,
        Tab::Calendar => 2,
    };
    let tabs = Tabs::new(vec![
        Line::from(i18n.tab_home),
        Line::from(i18n.tab_news),
        Line::from(i18n.tab_calendar),
    ])
    .select(tab_idx)
    .highlight_style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    );
    f.render_widget(tabs, row[1]);
}

fn draw_calendar(f: &mut Frame, area: Rect, app: &mut App, i18n: &I18n, interactive: bool) {
    let block = Block::bordered().title(i18n.tab_calendar);
    if app.calendar.is_empty() {
        let text = if let Some(e) = &app.calendar_error {
            format!("{} {e}", i18n.calendar_error_prefix)
        } else if app.refreshing {
            i18n.refreshing.to_string()
        } else {
            i18n.no_calendar.to_string()
        };
        let inner = block.inner(area);
        f.render_widget(block, area);
        f.render_widget(
            Paragraph::new(text).style(Style::default().fg(Color::DarkGray)),
            inner,
        );
        return;
    }

    let header = Row::new(vec![
        i18n.col_time.to_string(),
        i18n.col_region.to_string(),
        i18n.col_event.to_string(),
        i18n.col_imp.to_string(),
        i18n.col_actual.to_string(),
        i18n.col_forecast.to_string(),
        i18n.col_previous.to_string(),
    ])
    .style(Style::default().add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = app
        .calendar
        .iter()
        .map(|e| {
            Row::new(vec![
                e.time
                    .with_timezone(&Local)
                    .format("%m-%d %H:%M")
                    .to_string(),
                region(e),
                e.title.clone(),
                "★".repeat(e.importance as usize),
                e.actual.clone().unwrap_or_default(),
                e.forecast.clone().unwrap_or_default(),
                e.previous.clone().unwrap_or_default(),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Length(11),
            Constraint::Length(12),
            Constraint::Min(24),
            Constraint::Length(6),
            Constraint::Length(12),
            Constraint::Length(12),
            Constraint::Length(12),
        ],
    )
    .header(header)
    .block(block)
    .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    if interactive {
        f.render_stateful_widget(table, area, &mut app.cal_state);
    } else {
        f.render_widget(table, area);
    }
}

/// The Home dashboard: news list on the left, news detail (top-right) and the
/// financial calendar (bottom-right) on the right.
fn draw_home(f: &mut Frame, area: Rect, app: &mut App, i18n: &I18n) {
    let cols =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).split(area);
    draw_news_list(f, cols[0], app, i18n);
    let right =
        Layout::vertical([Constraint::Percentage(55), Constraint::Percentage(45)]).split(cols[1]);
    draw_detail(f, right[0], app, i18n);
    draw_calendar(f, right[1], app, i18n, false);
}

fn draw_news(f: &mut Frame, area: Rect, app: &mut App, i18n: &I18n) {
    let cols =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).split(area);
    draw_news_list(f, cols[0], app, i18n);
    draw_detail(f, cols[1], app, i18n);
}

/// The news item list (the left column of the dashboard and the News page).
fn draw_news_list(f: &mut Frame, area: Rect, app: &mut App, i18n: &I18n) {
    let list_block = Block::bordered().title(i18n.tab_news);
    if app.news.is_empty() {
        let text = if app.refreshing {
            i18n.refreshing.to_string()
        } else {
            i18n.no_news.to_string()
        };
        let inner = list_block.inner(area);
        f.render_widget(list_block, area);
        f.render_widget(
            Paragraph::new(text).style(Style::default().fg(Color::DarkGray)),
            inner,
        );
    } else {
        let items: Vec<ListItem> = app
            .news
            .iter()
            .map(|n| {
                let time = n
                    .timestamp
                    .map(|t| t.with_timezone(&Local).format("%m-%d %H:%M").to_string())
                    .unwrap_or_else(|| "──".to_string());
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("[{}] ", source_abbr(n.source)),
                        Style::default().fg(source_color(n.source)),
                    ),
                    Span::raw(format!("{time} ")),
                    Span::raw(n.content.replace('\n', " ")),
                ]))
            })
            .collect();
        let list = List::new(items)
            .block(list_block)
            .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
            .highlight_symbol("▸ ");
        f.render_stateful_widget(list, area, &mut app.news_state);
    }
}

fn draw_detail(f: &mut Frame, area: Rect, app: &App, i18n: &I18n) {
    let block = Block::bordered().title(i18n.detail_title);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let idx = match app.news_state.selected() {
        Some(i) => i,
        None => return,
    };
    let item = match app.news.get(idx) {
        Some(item) => item,
        None => return,
    };

    let label = Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD);
    let mut lines: Vec<Line> = Vec::new();

    // One line: source · time · url.
    let mut meta: Vec<Span> = vec![
        Span::styled(format!("{}: ", i18n.detail_source), label),
        Span::raw(item.source),
    ];
    if let Some(t) = item.timestamp {
        meta.push(Span::raw("   "));
        meta.push(Span::styled(format!("{}: ", i18n.detail_time), label));
        meta.push(Span::raw(
            t.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string(),
        ));
    }
    if let Some(u) = &item.url {
        meta.push(Span::raw("   "));
        meta.push(Span::styled(format!("{}: ", i18n.detail_url), label));
        meta.push(Span::raw(u.clone()));
    }
    lines.push(Line::from(meta));

    // Content, then analysis (when loaded for the selected item).
    lines.push(Line::default());
    lines.push(Line::from(item.content.clone()));
    if app.detail.item_id.as_deref() == Some(item.id.as_str()) {
        match (&app.detail.analysis, app.detail.loading_analysis) {
            (Some(a), _) => {
                lines.push(Line::default());
                lines.push(Line::from(vec![
                    Span::styled(format!("{}: ", i18n.detail_analysis), label),
                    Span::raw(a.clone()),
                ]));
            }
            (None, true) => {
                lines.push(Line::default());
                lines.push(Line::from(Span::styled(
                    format!("{}: {}", i18n.detail_analysis, i18n.loading),
                    label,
                )));
            }
            _ => {}
        }
    }

    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

/// Bottom status bar: status / error feedback on the left, and the
/// analysis/translate/speech/live/news/cal toggles + language + `h` hint
/// right-aligned on the right.
fn draw_status(f: &mut Frame, area: Rect, app: &App, i18n: &I18n) {
    let bar = Layout::horizontal([Constraint::Min(0), Constraint::Min(0)]).split(area);

    // Left: refreshing / paused / error / fallback feedback.
    let mut parts: Vec<String> = Vec::new();
    if app.refreshing {
        // Show the per-source progress ("获取 X 数据…") if a source is in
        // flight, else the generic refreshing label.
        parts.push(
            app.status
                .as_deref()
                .unwrap_or(i18n.refreshing)
                .to_string(),
        );
    } else if !app.live_on {
        parts.push(i18n.lbl_paused.to_string());
    }
    if let Some(msg) = &app.msg {
        parts.push(msg.clone());
    }
    if let Some(e) = &app.news_error {
        parts.push(format!("{} {e}", i18n.news_error_prefix));
    }
    if let Some(e) = &app.calendar_error {
        parts.push(format!("{} {e}", i18n.calendar_error_prefix));
    }
    let left = parts.join("   ");
    f.render_widget(
        Paragraph::new(left).style(Style::default().fg(Color::DarkGray)),
        bar[0],
    );

    // Right: the runtime toggles + language tag + `h` help hint. A live
    // countdown (seconds until the next auto-refresh) sits next to Live.
    let countdown = if !app.live_on {
        " —".to_string()
    } else if app.refreshing {
        " 0s".to_string()
    } else {
        let remaining = app
            .rc
            .interval
            .saturating_sub(app.last_refresh.elapsed().as_secs());
        format!(" {}s", remaining)
    };
    // Right: the runtime toggles + language tag + `h` help hint, with Live
    // moved to the far right and coloured green (on) / red (off).
    let news_label = if app.news_sources.is_empty() {
        "—".to_string()
    } else {
        app.news_sources
            .iter()
            .map(|id| source_abbr(id))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut parts: Vec<Span> = Vec::new();
    parts.push(Span::raw(format!(
        "{}:{}  ",
        i18n.lbl_analysis,
        on_off(i18n, app.analysis_on)
    )));
    parts.push(Span::raw(format!(
        "{}:{}  ",
        i18n.lbl_translate,
        on_off(i18n, app.translate_on)
    )));
    parts.push(Span::raw(format!(
        "{}:{}  ",
        i18n.lbl_speech,
        on_off(i18n, app.speech_on)
    )));
    parts.push(Span::raw(format!("{}:{}  ", i18n.lbl_news_src, news_label)));
    parts.push(Span::raw(format!(
        "{}:{}  ",
        i18n.lbl_cal_src,
        app.cal_served.display_name()
    )));
    parts.push(Span::raw(format!("{}  ", i18n.lang_label)));
    parts.push(Span::raw(format!("h {}  ", i18n.help_hint)));
    // Live is the rightmost element; green when on, red when off.
    let live_color = if app.live_on {
        Color::Green
    } else {
        Color::Red
    };
    parts.push(Span::styled(
        format!(
            "{}:{}{}",
            i18n.lbl_live,
            on_off(i18n, app.live_on),
            countdown
        ),
        Style::default().fg(live_color),
    ));
    f.render_widget(
        Paragraph::new(Line::from(parts)).alignment(Alignment::Right),
        bar[1],
    );
}

fn draw_help(f: &mut Frame, i18n: &I18n) {
    let area = centered_rect(72, 72, f.area());
    f.render_widget(Clear, area);
    // Render each keybinding as an aligned two-column row: key (fixed width,
    // highlighted) + description.
    let key_style = Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD);
    let lines: Vec<Line> = i18n
        .help_lines
        .iter()
        .map(|(key, desc)| {
            Line::from(vec![
                Span::styled(format!("{:<16}", key), key_style),
                Span::raw(*desc),
            ])
        })
        .collect();
    let para = Paragraph::new(lines)
        .block(Block::bordered().title(i18n.help_title))
        .wrap(Wrap { trim: false });
    f.render_widget(para, area);
}

/// A modal popup listing every news source (multi-select) and the calendar
/// providers (single-select). News rows show `[x]`/`[ ]`; the calendar row
/// shows `(o)`/`( )`. The cursor is reversed; Space toggles, Enter applies,
/// Esc / `f` closes.
fn draw_picker(f: &mut Frame, app: &mut App, i18n: &I18n) {
    let area = centered_rect(60, 80, f.area());
    f.render_widget(Clear, area);
    let items: Vec<ListItem> = picker_items()
        .iter()
        .map(|it| match it {
            PickerItem::News(id) => {
                let on = app.picker_news_sel.contains(id);
                let box_char = if on { "x" } else { " " };
                let marker_color = if on { Color::Green } else { Color::DarkGray };
                ListItem::new(Line::from(vec![
                    Span::styled(format!("[{box_char}] "), Style::default().fg(marker_color)),
                    Span::styled(
                        format!("[{}] ", source_abbr(id)),
                        Style::default().fg(source_color(id)),
                    ),
                    Span::raw(source_display(id)),
                ]))
            }
            PickerItem::Calendar(c) => {
                let on = *c == app.picker_cal_sel;
                let radio = if on { "o" } else { " " };
                let marker_color = if on { Color::Green } else { Color::DarkGray };
                ListItem::new(Line::from(vec![
                    Span::styled(format!("({radio}) "), Style::default().fg(marker_color)),
                    Span::styled("[Cal] ", Style::default().fg(Color::DarkGray)),
                    Span::raw(c.display_name()),
                ]))
            }
        })
        .collect();
    let list = List::new(items)
        .block(Block::bordered().title(i18n.picker_title))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("▸ ");
    f.render_stateful_widget(list, area, &mut app.picker_state);
}

/// The region shown for an event: country when the source provides a name
/// (Wallstreetcn), otherwise the currency code (Investing.com).
fn region(e: &adaq_news::CalendarEvent) -> String {
    if e.country.is_empty() {
        e.currency.clone()
    } else {
        e.country.clone()
    }
}

fn on_off(i18n: &I18n, on: bool) -> &'static str {
    if on { i18n.on } else { i18n.off }
}

fn source_color(id: &str) -> Color {
    match id {
        "eastmoney" => Color::Cyan,
        "jin10" => Color::Magenta,
        "sina" => Color::Blue,
        "10jqka" => Color::Green,
        "financialjuice" => Color::Yellow,
        "google" => Color::Red,
        "yahoo" => Color::LightRed,
        "cailianpress" => Color::LightCyan,
        _ => Color::White,
    }
}

/// Three-letter abbreviation for a news source id, used in the news list and
/// the status bar (e.g. eastmoney -> EMD, jin10 -> J10).
fn source_abbr(id: &str) -> &'static str {
    match id {
        "cailianpress" => "CLS",
        "eastmoney" => "EMD",
        "financialjuice" => "FJU",
        "google" => "GOO",
        "yahoo" => "YAH",
        "jin10" => "J10",
        "sina" => "SIN",
        "10jqka" => "THS",
        _ => "???",
    }
}

/// A centered popup area sized by percentages of the parent.
fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let v = Layout::vertical([
        Constraint::Percentage((100 - percent_y) / 2),
        Constraint::Percentage(percent_y),
        Constraint::Percentage((100 - percent_y) / 2),
    ])
    .split(area);
    Layout::horizontal([
        Constraint::Percentage((100 - percent_x) / 2),
        Constraint::Percentage(percent_x),
        Constraint::Percentage((100 - percent_x) / 2),
    ])
    .split(v[1])[1]
}
