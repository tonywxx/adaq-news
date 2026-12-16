# adaq-news — 领域语境（Domain Context）

> 仅术语表（ubiquitous language）。不含实现细节、规格或架构决策。
> 架构决策见 `docs/adr/`。

## 术语

- **新闻条目（News Item）** — 一条归一化后的财经新闻，是系统在内部流转的基本单位。含稳定 `id`、来源 `source`、清洗后的 `content`，以及可选的 `title` / `timestamp` / `url`。
- **来源（Source）** — 一个具体的新闻提供方（财联社 / 东方财富 / 金十数据 / 新浪7x24 / 同花顺 / FinancialJuice / Google News / Yahoo Finance）。每个来源自己掌握各自的接口地址、请求形态、解析逻辑与游标语义。
- **游标（Cursor）** — 每个来源的"已读到哪"的位置，对调用方不透明。两种情形：`Latest`（还没有位置，从上游最新处开始）与 `Resume(token)`（上一次抓取交回的令牌）。令牌由各来源自行编码 —— 财联社/金十/新浪/同花顺/英文 RSS 用 Unix 秒时间戳和该秒已读 ID 集合（兼容旧版纯时间戳），东方财富用 `MaxID` 字符串。"一个全新会话往后回播多远"不由来源决定，而由**回看窗口**决定。
- **轮询器（Poller）** — 按间隔驱动一个或多个来源、只把比游标新且落在回看窗口内的条目交给处理器的循环。
- **回看窗口（Backfill window）** — 一次实时会话愿意回溯播报的时间长度。默认 0，即只播报启动之后到达的新消息。
- **TTS / say** — macOS 的文本转语音，只存在于 CLI 二进制里，绝不在库里。库因此保持跨平台（可在量化后端的 Linux 服务器上运行）。CLI 通过 `say -r <语速>` 控制速度，默认 `380` 词/分钟（对齐 nfnews 的 `SayWait` 预设），可用 `--rate` 覆盖；`--no-speech` 可只显示不发声。完整 CLI 用法见 `README.md`。
- **舆情 / 情感分析（Sentiment）** — **不在本库范围内**。本库只负责"抓取 + 清洗"，产出 `NewsItem.content`；情感/舆情分析是上层（adaq 量化程序）的事，消费 `content` 即可。库刻意不定义任何情感相关接口。
- **财经日历（Economic Calendar）** — 一段带时间戳的宏观经济事件流（如利率决议、就业、CPI），每条含地区 / 货币 / 重要度（1–3）/ 事件名 / 实际值 / 预期值 / 前值。系统中由 `CalendarSource`（`Investing` / `Wallstreetcn`）抓取、`CalendarEvent` 归一化表示。主/备次序写在 `CalendarSource::CHAIN` 这一张表里（Investing.com 在 Cloudflare 后面，常返 403，故华尔街见闻作后备），抓取失败时沿链下一位重试，而不是在抓取路径里写死判断。与新闻同属"抓取"职责，但独立于 `NewsSource` 体系（结构不同：事件而非条目流），故单列模块；两者共用同一层 HTTP 抓取接缝。
- **TUI** — 交互式终端界面（`adaq-news tui`，ratatui + crossterm）。含首页、财经日历与新闻三个标签页，支持多语言（英文默认，按 `l` 切换中英文）与运行期开关（分析/翻译/朗读、新闻源、日历源）。首次启动且未配置时按语言选择数据源：**英文 → 英文新闻源 + Investing.com 日历；中文 → 推荐中英文组合 + 华尔街见闻日历**。启动语言与默认标签页由 `[tui]` 配置段控制（`default_language`、`default_tab`）。TUI 是 CLI 的表现层，仍消费 `CalendarSource` / `NewsSource` / `Poller`，不引入新的抓取逻辑。其状态机是一个归约器：`TuiEvent`（按键 / 后台结果 / 定时 tick）进，`App::reduce` 改状态并返回 `Vec<Command>`（抓取、加载详情、朗读、写配置、退出），副作用只在事件循环里发生 —— 因此状态迁移可在没有终端、runtime、磁盘和时钟的情况下被单测。语言切换只改界面文案，不改用户经 `f` 选择器选定并写入配置的数据源。

## 已确定的边界（来自领域质询）

- **默认综合新闻源为东方财富、FinancialJuice 和新浪 7x24。** Live、Once 和中文 TUI 共享此组合，分别提供带原文的中文资讯、英文宏观新闻和中文快讯。英文模式选择 FinancialJuice 和 Google News。金十与同花顺可单独启用。财联社与 Yahoo 保留手动入口，不参与默认轮询和快捷轮换。选择器内按 d 预选综合组合，不修改日历，按 Enter 才写入配置。
- **库只做抓取层。** 不引入 `SentimentAnalyzer` 之类的 trait，也不集成任何情感打分。舆情是独立的上层关注点。
- **日历 provider 的优先级只有一处。** `--calendar-source` > `[calendar].source`；`[tui].calendar_source`（`f` 选择器写入）在 TUI 侧最优先，其次是上面两者，最后才是启动语言的默认值。曾有两个键各自决定一件事，导致设了 `[calendar].source` 只改 CLI 不改 TUI。
