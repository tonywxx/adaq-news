# 更新日志（Changelog）

本文件记录本项目的所有显著变更。

格式遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，
版本号遵循 [Semantic Versioning](https://semver.org/lang/zh-CN/)。

## [未发布 / Unreleased]

### 变更

- **轮询器并发抓取到期来源。** `Poller::poll_once` 与 `Poller::run` 现在用
  `FuturesUnordered` 并发驱动到期来源，落实 ADR-0001"并发轮询"的决策。慢源
  （如 FinancialJuice 退避 30–90 秒）不再拖垮整批来源。对外接口不变。
- **`NewsSource` 接口不再泄漏 `reqwest::Client`。** `fetch(&self, since)` 去掉传输
  参数；来源经 `http::shared_client()` 自持 client。测试里的 mock 来源不再需要
  接收一个用不到的 client。
- **库与 CLI 配置切分。** 库的 `config` 模块已删除，`RunMode` 移入
  `sources/registry.rs`；TTS/LLM 设置（`SayMode`、`Backend`、提示词、解析）移入
  二进制新模块 `src/cli_config.rs`。对外发布的库不再携带 CLI 专属关切，符合
  CONTEXT.md"库只做抓取层"的边界。
- **`RssSource` 适配器折叠浅层 RSS 来源。** `google_news.rs` 与 `yahoofinance.rs`
  是纯透传模块，现由数据驱动的 `RssSource`（endpoint/referer/id）替代，从
  registry 数据行实例化。新增一个 RSS 源 = 一行 registry 数据，不再新建模块。
- **FinancialJuice 回退走同一 `NewsSource` 接缝。** X 抓取器现为 `XFinancialJuice`
  适配器；限流回退是普通的适配器替换（`fetch_with_fallback`），无需网络即可单测。
- **库内不再打印。** 轮询器告警改由可选回调 `Poller::on_error` 转出（CLI 接
  stderr）；库内所有 `eprintln!` 已移除。
- **新增中文即时新闻来源：金十数据、新浪 7x24 与同花顺。** `jin10` 抓取
  `jin10.com/flash_newest.js`（JSONP，北京时间游标）；`sina` 读取新浪 7x24 直播
  流（`zhibo_id=152`）；`ths` 读取同花顺实时快讯（`news.10jqka.com.cn`，
  unix 秒游标）。三者都加入默认 `live`/`once` 来源集，并有独立 CLI 子命令。

### 新增

- **财经日历。** 新增 `adaq_news::calendar` 模块，含 `CalendarEvent` 与
  `CalendarSource`（`Investing` / `Wallstreetcn`）。Investing.com 位于
  Cloudflare 之后，失败时**自动回退**到华尔街见闻（打印一行提示，不崩溃）。
  CLI 新增 `--calendar`（打印近一周窗口后退出）与
  `--calendar-source <investing|wallstreetcn>`，以及 `[calendar]` 配置段
  （`source`、`days`）。每次启动都会先打印一段近一周的日历横幅，再输出新闻。
- **交互式 TUI（`adaq-news tui`）。** ratatui + crossterm 应用，含*财经日历*
  标签（即上方近一周日历）与*新闻*标签（左侧来源列表 + 右侧含翻译/分析的详情
  面板）。多语言（默认英文，按 `l` 切换中英文；`h` 帮助、`r` 刷新）、运行期
  可切换分析/翻译/朗读（`a`/`t`/`s`）、可切换数据源（`n` 新闻、`c` 日历）。
  语言切换同时驱动数据源：**英文 → 英文新闻源 + Investing.com 日历；中文 →
  全部新闻源 + 华尔街见闻日历**（之后仍可用 `n` / `c` 覆盖）。TUI 的启动设置
  可通过新增的 `[tui]` 配置段设置（`default_language`、`default_tab`）。读取与
  CLI 其余部分相同的 `[calendar]` / `[run]` / `[general]` 配置及 CLI 覆盖项。
- `sources/jin10.rs`、`sources/sina7x24.rs`、`sources/tonghuashun.rs`（含
  httptest 覆盖）。
- `util::parse_beijing_time`：解析 `YYYY-MM-DD HH:MM:SS`（+08:00）时间戳。
- `scrub::extract_trailing_ascii_paren`：剥离半角 `(…)` 归属（同花顺中英文
  括号混用）。

### 修复

- `strip_dateline` 的调用方把已消费的 `日` 也传进了 suffix（`"日电，"` /
  `"日讯，"`），导致 dateline 从未被剥离。现改为不传 `日`（`"电，"` /
  `"讯，"`）；金十正文含内联 HTML，先剥 HTML 再剥 dateline。

### 删除

- `src/config.rs`（库的配置模块）
- `src/sources/google_news.rs`、`src/sources/yahoofinance.rs`（浅层包装）

### 测试

- 新增：FinancialJuice 经接缝回退测试；config 测试随模块迁至 `src/cli_config.rs`。
- 新增：`rss::fetch_rss`、`eastmoney`、`cailianpress`、`jin10`、`sina7x24`、
  `tonghuashun` 的 httptest 覆盖（解析 + 游标去重 + 限流/WAF 分类）；
  `dedup::keep_newer`、`scrub::*`、`registry::{sources_for_mode, is_english}`
  单测；轮询器并发回归测试（慢源不拖垮整批）。
- 测试 34 → 65 个，`cargo clippy --all-targets` 无警告，`cargo fmt --check` 通过。

## [0.1.0] - 2026-08-17

### 新增

- 异步财经新闻库（`Poller` / `NewsSource` / `NewsItem` / `Cursor`）与 macOS TTS CLI。
- 来源：财联社、东方财富、FinancialJuice（RSS + X 回退）、Google News、Yahoo Finance。
- TOML 配置与 CLI 覆盖；基于 OpenAI/Anthropic 兼容 LLM 后端的翻译与股市影响分析。
- ADR-0001（async 运行时）、CONTEXT.md 领域词汇表、CI 与发布工作流。

## 下一步（Next steps）

按价值排序的规划项，尚未登记为 issue。

### 回归测试（已完成）

- ~~httptest HTTP mock 测试（`rss::fetch_rss`、`eastmoney`、`cailianpress`）~~ —— 已完成。
- ~~`dedup::keep_newer`、`scrub::*`、`registry::{sources_for_mode, is_english}` 单测~~ —— 已完成。
- ~~并发回归测试（慢源不拖垮整批）~~ —— 已完成。

### 后续重构

- ~~`cli_config.rs` 仍混着 SayMode / Backend / TOML 结构——若再变大可按关注点拆分~~ —— 已完成；`Backend`/`ApiCompatibility`/提示词渲染已移入二进制私有的 `src/llm/` 模块。
- `RssSource` 与 `FinancialJuice` 都包着 `rss::fetch_rss`；若出现第三种重试策略，
  抽取共享的限流重试包装。
- 财联社接口修复后，将其接回默认轮询（领域边界见 CONTEXT.md）。
- 金十正文混合中文与英文翻译条目（feed 本身中英并存）；若不想要可考虑按语言过滤。

---

> English version: [CHANGELOG.md](CHANGELOG.md)
