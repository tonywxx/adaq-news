# adaq-news

> 英文文档：[README.md](README.md)

adaq 量化交易平台的新闻抓取库 + macOS 语音播报 CLI。

- **库 `adaq_news`**：异步财经新闻抓取（东方财富为默认来源之一；财联社源保留在代码中但 v1 默认不参与轮询；另含 FinancialJuice / Google News / Yahoo Finance 等英文源）。跨平台、无 macOS 依赖，可发布到 crates.io 供 adaq 量化程序调用。
- **CLI `adaq-news`**：实时监听新闻源，显示器输出，并通过 macOS `say` 语音播报；英文源可翻译为中文并做股市影响分析。

> 范围说明：本仓库**只做新闻抓取与清洗**。情感/舆情分析是上层（adaq 量化程序）的事，消费 `NewsItem.content` 即可；CLI 自带的"分析"只是可选的本地 LLM 增强，不属于库。

## 构建

```bash
cargo build --release
```

需要 Rust edition 2024 工具链（rustc 1.85+）。

## CLI 用法

```bash
adaq-news                 # 默认综合组合（东方财富 + FinancialJuice + 新浪 7x24），显示 + 语音播报
adaq-news live            # 同上（默认子命令）
adaq-news em              # 仅东方财富
adaq-news fj              # 仅 FinancialJuice（英文源）
adaq-news gn              # 仅 Google News 财经搜索（英文源，稳定备份）
adaq-news yahoo           # 仅 Yahoo Finance（英文源，尽力而为，可能被 Cloudflare 拦）
adaq-news en              # 仅两个英文源（FinancialJuice + Google News）
adaq-news jin10           # 仅金十数据中文快讯
adaq-news sina            # 仅新浪财经 7x24 中文快讯
adaq-news ths             # 仅同花顺中文快讯
adaq-news cls             # 仅财联社（接口当前失效，会跳过并告警一次）
adaq-news once            # 单次抓取后退出（不循环）
adaq-news tui             # 启动交互式 TUI（财经日历 + 新闻，多语言）
```

英文源（`financialjuice` / `google` / `yahoo`）抓到后，CLI 会先把内容译成中文（见下方"翻译与分析"），再用 `say` 播报。

默认 `live`、`once` 和未保存新闻源的中文 TUI 采用东方财富、FinancialJuice 和新浪 7x24，兼顾原文链接、英文宏观消息和中文快讯。英文 TUI 默认选用 FinancialJuice 和 Google News。已保存的选择优先。按 `f` → `d` 预选综合组合，按 Enter 保存或 Esc 取消，日历选择保持不变。需要原先的六源覆盖时，在选择器中加选金十、同花顺和 Google News。

### 全局参数（放在子命令之前）

| 参数                         | 说明                                                   | 默认                                 |
| ---------------------------- | ------------------------------------------------------ | ------------------------------------ |
| `--config <PATH>`            | 指定 TOML 配置文件路径                                 | `./adaq-news.toml`（缺失则生成默认） |
| `--reset-config`             | 重新生成默认配置并退出（覆盖前确认）                   | —                                    |
| `--no-speech`                | 禁用语音播报，仅显示                                   | 关                                   |
| `--no-analysis`              | 禁用 AI 股市影响分析                                   | 关                                   |
| `--force-translate`          | 即使开启分析也强制把英文译成中文                       | 关                                   |
| `--language <LANG>`          | 翻译/分析提示词的输出语言（如 `简体中文` / `English`） | `简体中文`                           |
| `--general-backend <NAME>`   | 翻译与分析共用后端                                     | `ollama`                             |
| `--translate-backend <NAME>` | 仅翻译后端（未指定 --general-backend 时）                             | general                              |
| `--analysis-backend <NAME>`  | 仅分析后端（未指定 --general-backend 时）                             | general                              |
| `--say-mode <MODE>`          | 播报内容：`both` / `news` / `analysis`                 | `analysis`                           |
| `--rate <RATE>`              | macOS `say` 语速（词/分钟）                            | `380`                                |
| `--voice <VOICE>`            | macOS `say` 嗓音，如 `Ting-Ting`                       | 系统默认                             |
| `--backfill <MIN>`           | 回看窗口（分钟），启动时回溯播报多久以内的旧闻         | `0`                                  |
| `--interval <SEC>`           | 轮询间隔（秒），对所有新闻源生效                       | `15`                                 |

示例：

```bash
adaq-news                            # 默认语速 380 播报（含中英文源）
adaq-news fj                         # 只听 FinancialJuice 英文即时财经
adaq-news gn                         # 只听 Google News 财经英文源
adaq-news en --no-speech             # 只看两个英文源的中文翻译，不发声
adaq-news --voice Ting-Ting fj       # 用指定中文嗓音播报 FJ
adaq-news --rate 250                 # 慢速播报
adaq-news --rate 500 --no-speech     # 快速、只显示不发声
adaq-news --backfill 30 once         # 抓取最近 30 分钟新闻后退出
adaq-news --no-analysis --say-mode news   # 只播报原文（不分析）
adaq-news --calendar                       # 只打印财经日历窗口后退出
adaq-news --calendar --calendar-source wallstreetcn   # 同上，但强制用华尔街见闻源
```

## 结构化输出与诊断

~~~sh
adaq-news once --backfill 60 --format json
adaq-news live --format jsonl
adaq-news --calendar --format json
adaq-news doctor
~~~

- 可在 `[run]` 中设置 `format`，命令行优先。`json` 返回数组，仅用于 `once` 或日历。`jsonl` 每行一条，支持实时订阅。默认回看 0 分钟，只接收启动后的新闻。
- 新闻记录包含 source、id、title、content、url、published_at 和 received_at。时间使用 RFC 3339 UTC，缺失字段为 `null`。用来源和 ID 共同识别新闻。结构化输出保留各源记录，跳过语音、模型和启动横幅，错误写入标准错误流。一次性抓取全部失败时返回非零退出码。
- 文本和 TUI 对最近 500 条范围内、发布时间相差不超过 5 分钟的跨源新闻合并显示。仅折叠空白，保留数字、符号和大小写。TUI 详情列出其他报道来源。
- `doctor` 会访问全部注册新闻源和两个日历源，并向配置的模型发送 `ping`，可能产生费用。仅在需要诊断时运行。任一来源为空或失败、模型不可用时返回非零退出码。

## 财经日历

文本模式启动时打印一段**近一周的财经日历**横幅（回看 `calendar.days` 天，默认 7 天）。支持两个数据源：

- **`investing`**（默认）—— Investing.com 财经日历。该接口位于 Cloudflare 之后；若拉取失败，CLI 会**自动回退**到华尔街见闻并打印一行提示。
- **`wallstreetcn`**（别名 `wscn`）—— 华尔街见闻宏观数据日历（普通 HTTPS，无挑战页）。

用 `--calendar`（或 `tui` 子命令）可只显示日历、不启动新闻监听。列：时间、地区、事件、重要度（1–3）、实际值 / 预期值 / 前值。

```bash
adaq-news                         # 启动横幅：近 7 天日历事件，随后进入新闻监听
adaq-news --calendar              # 仅日历，打印后退出
adaq-news --calendar-source wscn  # 强制用华尔街见闻
```

## TUI 应用

`adaq-news tui` 启动交互式终端界面（ratatui + crossterm）：

- 首页、新闻、日历三个标签页。按 `l` 只切换语言，按 `f` 选择并保存数据源。按 `H` 查看新闻源延迟、最近成功时间和累计错误。
- TUI 同时请求历史日历和未来 24 小时的事件。未公布且重要度至少为 3 的最近事件显示倒计时，提前 30、15、5、1 分钟变色提醒。提醒仅在终端显示。
- 按 `p` 暂停或恢复自动刷新。手动刷新也遵守来源最低间隔与限流等待时间。使用 `adaq-news tui --backfill 1440` 回看最近 24 小时内来源提供的新闻。
- **快捷键** —— `h` 帮助，`r` 刷新，`a`/`t`/`s` 切换分析/翻译/朗读（对应 `[general]` 配置开关），`n` 切换新闻数据源，`c` 切换财经日历数据源，`Tab`/←/→ 切换标签，`j`/`k`/↑/↓ 或 `PgUp`/`PgDn`/`g`/`G` 滚动，`Enter`/`Space` 朗读选中项，`q`/`Esc` 退出。

TUI 读取与 CLI 其余部分相同的 `[calendar]` / `[run]` / `[general]` / `[tui]` 配置及 CLI 覆盖项。

## 翻译与分析（仅 CLI，库不做）

英文条目在显示/播报前会被翻成简体中文，并可对新闻做股市影响分析。二者都通过配置的 LLM 后端完成，后端为 **OpenAI 兼容** 或 **Anthropic 兼容** 接口：

- 内置后端 `ollama`：`http://localhost:11434/v1/chat/completions`，模型 `kaelri/hy-mt2:1.8b`。
- 内置后端 `lmstudio`：`http://localhost:1234/v1/chat/completions`，模型 `lmstudio-model`（在 `[llm.lmstudio]` 改为你已加载的模型）。
- 也可在 `[llm.<name>]` 自定义任意 OpenAI/Anthropic 兼容端点（`compatibility` / `url` / `model` / `api_key`）。
- 后端选择优先级：`--general-backend` > 单项 CLI 参数 > `[models].general` > 单项配置 > 内置 `ollama`。
- 英文翻译策略：仅当分析关闭，或 `--force-translate` 开启时翻译；分析开启时默认**直接分析原文英文**（避免"为分析而翻译"）。
- 失败兜底：翻译或分析调用失败时不中断——翻译会原样保留英文，分析会跳过（不播报分析）。

> 翻译/分析只存在于 CLI（二进制私有的 `src/llm/` 模块），库 `adaq_news` 保持纯抓取层。

### 配置文件

首次运行若 `adaq-news.toml` 缺失会自动生成默认配置；也可用 `--reset-config` 重新生成。完整字段如下：

```toml
[general]
no_speech = false
no_analysis = false
force_translate = false

[language]
output = "简体中文"          # 提示词输出语言

[run]
mode = "live"              # live / cls / em / fj / gn / yahoo / en / jin10 / sina / ths / once
backfill = 0               # 分钟
interval = 15              # 秒

[calendar]
source = "investing"       # investing / wallstreetcn（别名 wscn）；investing 失败自动回退 wallstreetcn
days = 7                   # 回看天数（启动横幅显示近 `days` 天）

[tui]
default_language = "en"    # en / zh —— TUI 启动语言
default_tab = "calendar"   # calendar / news —— 启动打开的标签页

[tts]
say_mode = "analysis"      # both / news / analysis
rate = 380
voice = ""                 # 留空用系统默认嗓音

[models]
general = "ollama"         # 翻译与分析共用；也可分别设 translate / analysis

[llm.ollama]
compatibility = "openai"
url = "http://localhost:11434/v1/chat/completions"
model = "kaelri/hy-mt2:1.8b"

[llm.my-anthropic]         # 任意自定义端点
compatibility = "anthropic"
url = "https://api.anthropic.com/v1/messages"
model = "claude-x"
api_key = "sk-..."

[prompts]
translate = "翻译成{language}:{text}"
analysis = "分析新闻，用{language}精简回复其对股市的影响:{text}"
```

`{language}` 在解析时被替换为 `[language].output`；`{text}` 被替换为新闻正文。未配置时回退到内置提示词。

## 作为库使用（供 adaq 量化程序）

```rust
use adaq_news::{Eastmoney, Poller};
use std::time::Duration;

#[tokio::main]
async fn main() {
    let mut poller = Poller::new()
        .backfill(0)
        .with_source(Box::new(Eastmoney), Duration::from_secs(10));

    // 单次抓取
    for item in poller.poll_once().await {
        println!("{}: {}", item.source, item.content);
        // -> 交给舆情/情感分析层
    }

    // 或持续轮询，每个新条目交给处理器
    poller
        .run(|item| println!("{}: {}", item.source, item.content))
        .await;
}
```

核心类型：

- `NewsSource` —— 新闻源 trait，新增来源只需实现一个 `impl`。
- `NewsItem` —— 归一化新闻条目（`id` / `source` / `content` / `title` / `timestamp` / `url`）。
- `Cursor` —— 每个来源不透明的"已读到哪"的位置标记，由 `Poller` 维护。
- `Poller` —— 按间隔驱动来源、只产出比游标新且落在回看窗口内的条目。

## 已知问题

- **财联社（CLS）接口已失效**：原 `cls.cn/nodeapi/updateTelegraphList` 于 2026 年返回应用层 404（接口被重做，疑似需要请求签名）。`sources/cailianpress.rs` 保留在代码中，CLI 的 `cls` 子命令仍可用，待接口修复后接入。默认组合不含财联社。
- **Yahoo Finance** 本次检查返回 HTTP 404。Yahoo 和财联社保留手动选择入口，快捷轮换会跳过这两个来源。
- **FinancialJuice 可能被限频**：FJ 有反爬，短时间高频请求会临时返回挑战页（抓不到条目、告警一次）。该源最低轮询间隔为 60 秒；密集测试后请稍候再试。

## 文档

- 更新日志：[`CHANGELOG.zh-CN.md`](CHANGELOG.zh-CN.md)（English: [`CHANGELOG.md`](CHANGELOG.md)）
- 领域术语与边界：`CONTEXT.md`
- 架构决策（async 运行时选型等）：`docs/adr/`

## License

Apache-2.0
