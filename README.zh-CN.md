# adaq-news

> 英文文档：[README.md](README.md)

adaq 量化交易平台的新闻抓取库 + macOS 语音播报 CLI。

- **库 `adaq_news`**：异步财经新闻抓取（东方财富为默认可用源；财联社源保留在代码中但 v1 默认不参与轮询；另含 FinancialJuice / Google News / Yahoo Finance 等英文源）。跨平台、无 macOS 依赖，可发布到 crates.io 供 adaq 量化程序调用。
- **CLI `adaq-news`**：实时监听新闻源，显示器输出，并通过 macOS `say` 语音播报；英文源可翻译为中文并做股市影响分析。

> 范围说明：本仓库**只做新闻抓取与清洗**。情感/舆情分析是上层（adaq 量化程序）的事，消费 `NewsItem.content` 即可；CLI 自带的"分析"只是可选的本地 LLM 增强，不属于库。

## 构建

```bash
cargo build --release
```

需要 Rust edition 2024 工具链（rustc 1.85+）。

## CLI 用法

```bash
adaq-news                 # 默认：实时监听全部（东方财富 + 金十数据 + 新浪7x24 + 同花顺 + FinancialJuice + Google News），显示 + 语音播报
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
| `--translate-backend <NAME>` | 仅翻译后端（覆盖 general）                             | general                              |
| `--analysis-backend <NAME>`  | 仅分析后端（覆盖 general）                             | general                              |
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

## 财经日历

每次启动都会打印一段**近一周的财经日历**横幅（回看 `calendar.days` 天，默认 7 天）。支持两个数据源：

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

- **两个标签页** —— *日历*（即上方近一周日历）与 *新闻*（左侧来源列表，右侧详情面板含翻译/分析）。
- **多语言** —— 默认英文；按 `l` 在英文与简体中文之间切换。界面外壳（标题、标签、帮助）会本地化；新闻内容原样展示。语言切换同时会切换数据源：**英文 → 英文新闻源 + Investing.com 日历**；**中文 → 全部新闻源 + 华尔街见闻日历**（之后仍可用 `n` / `c` 覆盖）。启动语言与默认标签页可在配置中设置（`[tui]` 的 `default_language` / `default_tab`）。
- **快捷键** —— `h` 帮助，`r` 刷新，`a`/`t`/`s` 切换分析/翻译/朗读（对应 `[general]` 配置开关），`n` 切换新闻数据源，`c` 切换财经日历数据源，`Tab`/←/→ 切换标签，`j`/`k`/↑/↓ 或 `PgUp`/`PgDn`/`g`/`G` 滚动，`Enter`/`Space` 朗读选中项，`q`/`Esc` 退出。

TUI 读取与 CLI 其余部分相同的 `[calendar]` / `[run]` / `[general]` / `[tui]` 配置及 CLI 覆盖项。

## 翻译与分析（仅 CLI，库不做）

英文条目在显示/播报前会被翻成简体中文，并可对新闻做股市影响分析。二者都通过配置的 LLM 后端完成，后端为 **OpenAI 兼容** 或 **Anthropic 兼容** 接口：

- 内置后端 `ollama`：`http://localhost:11434/v1/chat/completions`，模型 `kaelri/hy-mt2:1.8b`。
- 内置后端 `lmstudio`：`http://localhost:1234/v1/chat/completions`，模型 `lmstudio-model`（在 `[llm.lmstudio]` 改为你已加载的模型）。
- 也可在 `[llm.<name>]` 自定义任意 OpenAI/Anthropic 兼容端点（`compatibility` / `url` / `model` / `api_key`）。
- 后端选择优先级：`--*-backend` CLI 参数 > 配置文件 `[models]` > 内置 `ollama`。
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

- **财联社（CLS）接口已失效**：原 `cls.cn/nodeapi/updateTelegraphList` 于 2026 年返回应用层 404（接口被重做，疑似需要请求签名）。`sources/cailianpress.rs` 保留在代码中，CLI 的 `cls` 子命令仍可用，待接口修复后接入。默认 `live` 只跑东方财富。
- **英文源的选择与 TLS**：`reqwest` 默认用 **native-tls（macOS Secure Transport）** 时，FinancialJuice 与 Google News 正常，但 Yahoo（Cloudflare）会返回挑战页、CNBC（Akamai）会卡住握手；换 rustls 则反过来。因此当前固定用 native-tls，英文集为 **FinancialJuice + Google News**（Google News 作为 Yahoo 的可靠替代备份），Yahoo 仅保留为尽力而为子命令。
- **FinancialJuice 可能被限频**：FJ 有反爬，短时间高频请求会临时返回挑战页（抓不到条目、告警一次）。正常轮询（默认 15s 间隔）不受影响；密集测试后请稍候再试。

## 文档

- 更新日志：[`CHANGELOG.zh-CN.md`](CHANGELOG.zh-CN.md)（English: [`CHANGELOG.md`](CHANGELOG.md)）
- 领域术语与边界：`CONTEXT.md`
- 架构决策（async 运行时选型等）：`docs/adr/`

## License

Apache-2.0
