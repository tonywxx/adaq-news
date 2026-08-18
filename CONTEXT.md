# adaq-news — 领域语境（Domain Context）

> 仅术语表（ubiquitous language）。不含实现细节、规格或架构决策。
> 架构决策见 `docs/adr/`。

## 术语

- **新闻条目（News Item）** — 一条归一化后的财经新闻，是系统在内部流转的基本单位。含稳定 `id`、来源 `source`、清洗后的 `content`，以及可选的 `title` / `timestamp` / `url`。
- **来源（Source）** — 一个具体的新闻提供方（财联社 / 东方财富 / 金十数据 / 新浪7x24 / 同花顺 / FinancialJuice / Google News / Yahoo Finance）。每个来源自己掌握各自的接口地址、请求形态、解析逻辑与游标语义。
- **游标（Cursor）** — 每个来源的、不透明的"已读到哪"的位置标记。财联社把它编码成 unix 秒时间戳，东方财富把它编码成 `MaxID` 字符串，金十/新浪/同花顺/英文 RSS 源编码成 unix 秒时间戳。空串 `""` 表示"从最新可用处开始"。
- **轮询器（Poller）** — 按间隔驱动一个或多个来源、只把比游标新且落在回看窗口内的条目交给处理器的循环。
- **回看窗口（Backfill window）** — 一次实时会话愿意回溯播报的时间长度。默认 0，即只播报启动之后到达的新消息。
- **TTS / say** — macOS 的文本转语音，只存在于 CLI 二进制里，绝不在库里。库因此保持跨平台（可在量化后端的 Linux 服务器上运行）。CLI 通过 `say -r <语速>` 控制速度，默认 `380` 词/分钟（对齐 nfnews 的 `SayWait` 预设），可用 `--rate` 覆盖；`--no-speech` 可只显示不发声。完整 CLI 用法见 `README.md`。
- **舆情 / 情感分析（Sentiment）** — **不在本库范围内**。本库只负责"抓取 + 清洗"，产出 `NewsItem.content`；情感/舆情分析是上层（adaq 量化程序）的事，消费 `content` 即可。库刻意不定义任何情感相关接口。
- **财经日历（Economic Calendar）** — 一段带时间戳的宏观经济事件流（如利率决议、就业、CPI），每条含地区 / 货币 / 重要度（1–3）/ 事件名 / 实际值 / 预期值 / 前值。系统中由 `CalendarSource`（`Investing` / `Wallstreetcn`）抓取、`CalendarEvent` 归一化表示；Investing.com 失败会自动回退到华尔街见闻。与新闻同属"抓取"职责，但独立于 `NewsSource` 体系（结构不同：事件而非条目流），故单列模块。
- **TUI** — 交互式终端界面（`adaq-news tui`，ratatui + crossterm）。含*财经日历*与*新闻*两个标签页，支持多语言（英文默认，按 `l` 切换中英文）与运行期开关（分析/翻译/朗读、新闻源、日历源）。语言切换联动数据源：**英文 → 英文新闻源 + Investing.com 日历；中文 → 全部新闻源 + 华尔街见闻日历**。启动语言与默认标签页由 `[tui]` 配置段控制（`default_language`、`default_tab`）。TUI 是 CLI 的表现层，仍消费 `CalendarSource` / `NewsSource` / `Poller`，不引入新的抓取逻辑。

## 已确定的边界（来自领域质询）

- **v1 默认中文即时新闻 = 东方财富 + 金十数据 + 新浪7x24 + 同花顺。** 财联社老接口（`cls.cn/nodeapi/updateTelegraphList`）已于 2026 年返回应用层 404（接口被重做，疑似需要请求签名），因此财联社源保留在代码里（`sources/cailianpress.rs`），但默认不参与轮询；CLI 的 `cls` 子命令仍可用，待接口修复后接入。英文源默认 FinancialJuice + Google News。
- **库只做抓取层。** 不引入 `SentimentAnalyzer` 之类的 trait，也不集成任何情感打分。舆情是独立的上层关注点。
