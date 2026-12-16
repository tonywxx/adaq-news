# 更新日志（Changelog）

本文件记录本项目的所有显著变更。

格式遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，
版本号遵循 [Semantic Versioning](https://semver.org/lang/zh-CN/)。

## [未发布 / Unreleased]

### 变更

- **默认新闻源调整**。Live、Once 和中文 TUI 默认使用东方财富、FinancialJuice 与新浪 7x24。在数据源选择器内按 `d` 预选推荐组合，按 Enter 保存。已保存的新闻源和日历设置继续生效。
- Investing 财经日历按游标抓取后续页面，补齐第一页未覆盖的近期事件和待公布事件。
- **所有 HTTP 抓取统一走一个接缝。** `sources/http.rs` 与 `sources/pipeline.rs` 由
  `sources/fetch.rs` 取代：请求头、客户端超时、`Retry-After` 解析、反爬页面判定与限流重试
  都归它所有。此前 RSS 源把 429/503 映射成 `RateLimited`，中文快讯源与日历却映射成
  `UpstreamStatus`（甚至完全忽略状态码），三个 HTTP 客户端各有三种超时——其中一个根本没有超时。
  日历现在与新闻源共用同一层接缝。
- **三个中文快讯源收成一个适配器。** `sina7x24.rs`、`jin10.rs`、`tonghuashun.rs` 由
  `sources/flash.rs` 取代：一条 `FlashSpec`（端点、条目路径、字段映射、清洗配方）加一个
  `FlashFeed` 实现，即 `RssSource` 已有的形态。约 150 行同构样板、5 份 WAF 守卫副本与 5 处
  游标解码随之消失；身份与展示信息取自 registry 行，来源 id 只写一次。
- **`SourceSpec` 变回数据。** `build: fn() -> Box<dyn NewsSource>` 换成 `Feed` 枚举，TUI
  显示的三字母标签与颜色也进表（`registry::source_tag`），替掉 `tui/draw.rs` 的两张查表与
  八个 `build_*` 包装函数。
- **`Cursor` 说的是真话。** 它是 `Cursor::Latest | Cursor::Resume(token)`，不再是一个文档上
  把空串解释成"从最新处开始"、实际却被六个源里的五个解码成 unix 纪元的 String。去重边界与
  回看窗口各自只有一个所有者（`dedup::keep_newer`、`Poller`）。
- **`NewsError` 不再暴露 transport。** `Http` 的第二字段改为消息字符串，`reqwest` 退出公开
  接口——这本来就是 `NewsSource` 文档已作出的承诺。
- **`Poller` 两个观察者参数一致。** `on_progress` 收显示名而 `on_error` 收 id；现在两者都收
  id，标签由调用方经 registry 解析。
- **东方财富时间戳按北京时间解析。** 原先按 UTC 解析 `showtime`，使每条东财条目相对其他中文源
  早了八小时，而其他源对同一格式按北京墙钟解析。
- **TUI 成为一个归约器。** `TuiEvent` → `App::reduce` → `Vec<Command>`；朗读、写配置与派生
  后台任务集中在 `perform`，不再散在按键处理里。选择器、新闻列表、日历表与详情面板作为带各自
  测试的内部切片落在 `tui/{picker,news_store,calendar_store,detail_store}.rs`。`draw` 现在接收
  `&App`：渲染器对每个列表的光标做一份副本布局，因为这里只有选中标的位置会移动视口，所以等价。`news_mode` 变为
  `Option<RunMode>`：手工选定的源集不再让 `n` 从一个用户根本没在过的预设继续。选择器光标与其他
  列表一致地钳制两端，不再环绕。
- **`cli_config::resolve` 是函数而非退出。** 它返回 `Result`，由 CLI 在 `main` 顶部打印并
  exit(2)。每个 schema 段都被解构，所以往配置里加键，在 `resolve` 说明其解析方式之前是编译错误
  ——此前一个字段可以加进 `[general]`、正常解析、却永远无人读取。
- **一个概念只有一个日历 provider。** `[tui].calendar_source` 原本独立于并悄悄压过
  `[calendar].source`，导致设了后者只改 CLI 不改 TUI。优先级现在在 `resolve` 里排定：选择器
  记忆 > `--calendar-source` / `[calendar].source` > 启动语言。
- **财经日历遇到限流先重试一次再回退。** 429/503 现在会向同一个 provider 再试一次，等待时长按
  `Retry-After` 但封顶 3 秒——此前第一次限流就直接回退到华尔街见闻。重试工具与新闻源共用，且把
  退避函数交给调用方：后台轮询可以尊重很长的 `Retry-After`，启动横幅不行。
- **`CliOverrides` 就是 clap 的参数集。** `Cli` 以 flatten 方式内嵌它，而不是镜像它的 14
  个字段：19 行手写的 `Cli → CliOverrides` 拷贝消失，flag 也不可能再与解析器读到的值漂移。
  开关型参数用裸 `bool`，`resolve` 把 `false` 视为"未给出"，配置文件仍然优先。加一个选项现在
  就是 `CliOverrides` 一个字段 + 某个 `[section]` 一个键，而 `resolve` 的穷尽解构让漏掉任一处
  都成为编译错误。
- **`--calendar-source` 拒绝未知 provider。** 它原本是 `Option<String>` 用 `and_then` 解析，
  所以 `--calendar-source bogus` 会静默退回配置文件——而 `--say-mode` 走 clap 的 `value_enum`
  会报错。现在两者都经 clap，失败时列出可接受值。（文件里写错的 `[calendar].source` 仍与之前
  一样回退到默认值。）
- **未知配置键成为错误。** 每个 `[section]` 加上 `#[serde(deny_unknown_fields)]`，
  `adaq-news.toml` 里的拼写错误会被报告而非忽略。
- **`should_translate` 变成 `enrichment::plan`。** "只有英文源会被翻译，且翻译是分析之外的事
  ——除非两者都要"这条规则原本在 `present()` 与 `load_detail()` 各写一遍，现在只有一个函数；
  详情面板接收产出的 `Plan`，不再自行推导加载状态。
- **一张快捷键表，不再并排两份。** 帮助浮层的英文与中文列表过去必须同步编辑，而且已经在键名上
  分叉了（`Enter / Space` vs `Enter / 空格`）。`i18n::HELP` 现在是一张
  `(键, 英文, 中文)` 表——键名不属于可本地化内容，只有描述是——`I18n::help_lines` 取对应列。
- **库对外接口：** `Jin10`、`Sina7x24`、`Tonghuashun` 不再是导出类型，改导出
  `FlashFeed`/`FlashSpec` 与 `registry::FeedColor`。`RunMode` 新增 `RunMode::ALL`；
  `ids_for_mode` 返回 `&'static [&'static str]`——读取预设 id 不再先构造其适配器。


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

- 测试从 47 个增至 170 个。每个来源适配器都通过自己的端点接缝对着 `httptest` 本地 mock 运行，
  TUI 的迁移表在无终端情况下被断言，配置文件搜索顺序成为纯函数并有测试。
- 四个渲染测试通过 `ratatui` 的 `TestBackend` 跑真正的 `draw`，按渲染出来的内容断言新闻列表、
  日历表、帮助浮层与数据源选择器——同时也钉住了"渲染只需要 `&App`"这一点。
- `FinancialJuice` 曾是唯一没有端到端覆盖的源；现在它由接缝上的两个适配器构成，其"重试后回退"
  路径可用捕获的 RSS 与 X 页面正文测试。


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
