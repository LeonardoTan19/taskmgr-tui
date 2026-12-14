<!-- Improved compatibility of back to top link -->
<a id="readme-top"></a>

<!-- PROJECT SHIELDS -->
[![Rust][rust-shield]][rust-url]
[![Platform][platform-shield]][repo-url]
[![Status][status-shield]][repo-url]
[![License][license-shield]][license-url]

<br />
<div align="center">
  <h3 align="center">taskmgr-tui</h3>

  <p align="center">
    运行在终端里的跨平台任务管理器
    <br />
    <a href="https://github.com/LeonardoTan19/taskmgr-tui"><strong>浏览仓库 »</strong></a>
    <br />
    <br />
    <a href="docs/ARCHITECTURE.md">架构文档</a>
  </p>
</div>

<!-- TABLE OF CONTENTS -->
<details>
  <summary>目录</summary>
  <ol>
    <li><a href="#关于项目">关于项目</a>
      <ul>
        <li><a href="#built-with">Built With</a></li>
      </ul>
    </li>
    <li><a href="#开始使用">开始使用</a>
      <ul>
        <li><a href="#环境要求">环境要求</a></li>
        <li><a href="#构建">构建</a></li>
        <li><a href="#安装">安装</a></li>
      </ul>
    </li>
    <li><a href="#使用">使用</a>
      <ul>
        <li><a href="#键盘操作">键盘操作</a></li>
        <li><a href="#性能录制">性能录制</a></li>
        <li><a href="#配置">配置</a></li>
      </ul>
    </li>
    <li><a href="#路线图">路线图</a></li>
    <li><a href="#目录结构">目录结构</a></li>
    <li><a href="#许可证">许可证</a></li>
  </ol>
</details>

<!-- ABOUT THE PROJECT -->
## 关于项目

`taskmgr-tui` 是一个运行在终端里的跨平台任务管理器，面向 Windows 与 Linux。
它以 Windows 任务管理器的信息组织方式为参考，在终端中提供进程列表、
整机性能指标和历史曲线，适合在 Windows Terminal、WSL 和 Linux 终端中使用。

项目已完成第六个里程碑，支持进程树、性能监控、服务启停、启动项切换、登录会话查看、
中英文切换、配置热重载和性能录制。

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

### Built With

| 用途 | 选择 |
|---|---|
| 语言 | Rust（edition 2024） |
| TUI | ratatui + crossterm |
| 系统数据 | sysinfo；进程身份核验与控制、服务、启动项、登录会话由平台原生实现补充 |
| 序列化 | serde、serde_json、toml |
| CLI | clap |
| 日志 | tracing + tracing-subscriber + tracing-appender |
| 错误 | color-eyre |
| 国际化 | 编译期嵌入 TOML，运行时切换语言 |

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- GETTING STARTED -->
## 开始使用

### 环境要求

- Rust 1.95 及以上
- Windows 或 Linux
- 交互界面需要终端，命令行录制可在无界面环境运行

### 构建

```bash
git clone https://github.com/LeonardoTan19/taskmgr-tui.git
cd taskmgr-tui
cargo build --release
```

运行：

```bash
cargo run -- --readonly   # 只读查看
cargo run                 # 确认后可结束进程、启停服务或切换启动项
cargo test
```

### 安装

**一键安装（推荐）**

Linux / WSL：

```bash
curl -fsSL https://raw.githubusercontent.com/LeonardoTan19/taskmgr-tui/main/scripts/install.sh | sh
```

Windows PowerShell：

```powershell
irm https://raw.githubusercontent.com/LeonardoTan19/taskmgr-tui/main/scripts/install.ps1 | iex
```

**手动下载**

从 [Releases](https://github.com/LeonardoTan19/taskmgr-tui/releases) 下载：

| 平台 | 架构 | 文件 |
|---|---|---|
| Linux（glibc） | x86_64 | `taskmgr-tui-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz` |
| Linux（musl） | x86_64 | `taskmgr-tui-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz` |
| Linux（glibc） | aarch64 | `taskmgr-tui-vX.Y.Z-aarch64-unknown-linux-gnu.tar.gz` |
| Windows | x86_64 | `taskmgr-tui-vX.Y.Z-x86_64-pc-windows-msvc.zip` |

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- USAGE -->
## 使用

启动后默认进入进程页。按 `Tab` 依次切换到性能、服务、启动项和登录会话，按 `Shift+Tab` 返回上一页。

```bash
taskmgr-tui                 # 正常运行
taskmgr-tui --readonly      # 只读模式
taskmgr-tui --config <路径> # 指定配置文件
taskmgr-tui --lang zh-CN    # 指定中文，也支持 en-US 和 auto
taskmgr-tui --log-level warn
```

### 键盘操作

按 `r` 刷新当前页，按 `R` 重载配置，按 `L` 切换中英文，按 `q` 退出。
进程、服务、启动项和登录会话页按 `f` 过滤。启动项可按名称、状态和来源匹配。
输入时按 `Enter` 应用或按 `Esc` 取消，应用后按 `Esc` 清除过滤。
`Ctrl+C` 在任何界面都可退出。

### 性能录制

按 `o` 开始系统录制，或在进程列表按 `O` 同时录制选中的进程。按 `o` 停止，退出时自动保存。只读模式也支持录制。

```bash
taskmgr-tui record                                    # Ctrl+C 停止
taskmgr-tui record --duration 30m --output run.jsonl
taskmgr-tui record --interval 500ms --process 1234
taskmgr-tui record --process-name game.exe
```

进程名和可执行文件名按完整名称匹配，重名时选择最新启动的实例。进程退出后继续录制系统指标。
每次创建一个新的 [JSONL 文件](docs/ARCHITECTURE.md#jsonl-v1)，已有文件不会被覆盖。进程录制会包含 PID、进程名和可用的可执行文件路径，请留意分享范围。

默认目录为 Linux 的 `$XDG_DATA_HOME/taskmgr-tui/recordings/`（通常在 `~/.local/share/` 下）或 Windows 的 `%LOCALAPPDATA%\taskmgr-tui\recordings\`。

### 配置

启动时读取 Linux 的 `~/.config/taskmgr-tui/config.toml` 或
Windows 的 `%APPDATA%\taskmgr-tui\config.toml`，也可以用 `--config <路径>` 指定文件。
以下示例与[内置默认值](src/config/default.toml)一致：

```toml
[intervals]
system = "1s"
processes = "1s"
disks = "2s"
networks = "1s"
gpus = "1s"
services = "10s"
startup = "60s"
sessions = "30s"

[record]
interval = "1s"
output_dir = ""

[history]
points = 300
window = "60s"

[safety]
readonly = false
confirm_dangerous = true

[ui]
language = "auto"  # auto / zh-CN / en-US
theme = "default"  # default / amber / violet

[keybindings.global]
quit = "q"
refresh = ["r", "F5"]
reload = "R"
language = "L"
record = "o"

[keybindings.processes]
record = "O"

[keybindings.list]
filter = "f"

[logging]
level = "info"
dir = ""
retain_days = 7
```

`record.interval` 控制写入间隔，重载后从下一次录制生效。TUI 录制沿用各域的采样间隔。
命令行显式指定 `--interval` 时同时调整采样间隔，采样仍受 250ms 下限约束。写入更快时，相邻样本可能共享同一个采样时间。

采样间隔支持整数加 `ms`、`s` 或 `m`，最小 250ms。`points` 是每个性能域保留的最大样本数。
`history.window` 控制图表显示的最近时长，支持正整数加 `ms`、`s` 或 `m`，默认 60 秒。

- 默认路径无文件时使用内置配置。文件损坏或安全项无效时启动为只读，重载失败则保留原配置。
  解除只读需显式设置 `readonly = false`。`--readonly` 始终优先。写操作默认需要确认。
- `auto` 依次检查 `LC_ALL`、`LC_MESSAGES`、`LANG`，中文环境显示中文，其他环境显示英文。
  `L` 仅临时切换语言，重载后恢复命令行或文件指定的语言。
- 日志级别按 `--log-level`、`RUST_LOG`、`logging.level` 的顺序取值，支持热重载。
  日志目录和保留天数重启后生效。Linux 默认目录为 `$XDG_STATE_HOME/taskmgr-tui/logs`
  或 `~/.local/state/taskmgr-tui/logs`，Windows 为 `%LOCALAPPDATA%\taskmgr-tui\logs`。

#### 自定义快捷键

只需写要修改的动作。比如把所有列表的过滤键换成 `/`，并为刷新设置两个按键，可以在配置文件中使用以下内容。已有同名分组时直接修改组内字段。

```toml
[keybindings.list]
filter = "/"

[keybindings.global]
refresh = ["Ctrl+r", "F5"]
```

保存后按当前的重载键（默认 `R`）。一个字符串或非空数组会替换该动作的整组按键，底部提示显示第一个。删除该项并重载即可恢复默认值。

| 分组 | 适用范围 |
|---|---|
| `global` | 退出、刷新、重载、语言、切换页签、系统录制 |
| `list` | 各页导航，以及进程、服务、启动项、登录会话的过滤与清除 |
| `processes` | 进程列表、树、详情、结束操作、表头排序和进程录制 |
| `performance` | 性能层级导航和展开折叠 |
| `services`、`startup` | 各自的启停或启用开关 |

- [完整动作表和默认键位](src/config/default.toml)支持单个可见 ASCII 字符、`Space`、`Enter`、`Tab`、方向键、翻页键、`F1` 到 `F24` 等。使用 `+` 连接 `Ctrl`、`Alt`、`Shift`，如 `Alt+k`、`Shift+Tab`。普通字母区分大小写，`Shift+x` 等同于 `X`。部分组合键可能被终端拦截。
- 不同页签或不同焦点可以复用按键。例如 `processes.fold` 和 `processes.sort` 都能用 `Space`。同一焦点下可交换两个动作的键。冲突项回退默认值，状态栏和日志提示相关字段。
- `Ctrl+C` 固定退出。输入过滤词时保留文本编辑键，确认弹窗仍用 `y` 确认、`n` 或 `Esc` 取消。
- 旧版 `[keybindings]` 单字符配置仍可使用，并保留原有的方向键、`F5` 和 `Delete` 别名。新旧配置同时出现时，分组配置优先。

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- ROADMAP -->
## 路线图

- [x] 里程碑 1：终端生命周期 + 单页签进程列表
- [x] 里程碑 2：分域采样 + Store/History + 性能页
- [x] 里程碑 3：页签框架 + 进程树（排序/过滤缓存、折叠、详情、结束进程树）
- [x] 里程碑 4：服务、启动项、登录会话（原生 sources、写操作与权限错误分类）
- [x] 里程碑 5：配置、主题、键位、i18n、日志（热重载、语言切换、日志文件与采样线程健康）
- [x] 里程碑 5.1：按作用域配置快捷键、组合键、多键绑定和冲突检测
- [x] 里程碑 6：录制（headless `taskmgr-tui record`、TUI 启停、JSONL、进程级录制）
- [ ] 里程碑 7：跨模块回归、文档核对、Windows 交叉检查与性能调优

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

## 目录结构

```text
taskmgr-tui/
├── Cargo.toml
├── README.md
├── docs/
├── src/
│   ├── main.rs        # 入口：初始化与模式选择
│   ├── cli.rs         # 命令行参数
│   ├── app/           # 全局状态、主循环、页签注册、键位、动作分发
│   ├── config/        # 配置加载与默认值
│   ├── core/          # 领域模型、进程树算法、全局动作，无 IO
│   ├── sources/       # 数据源：sysinfo 适配与平台原生实现
│   ├── collect/       # 分域采样、快照、历史
│   ├── commands/      # 写命令队列、执行器、只读策略与结果
│   ├── record/        # 性能录制（JSONL）与 headless 入口
│   ├── ui/            # 布局、组件、各页签绘制
│   ├── events/        # 输入、定时、命令结果合并
│   ├── terminal/      # raw mode、备用屏幕、恢复、panic hook
│   ├── i18n.rs        # 语言选择与运行时切换
│   ├── logging.rs     # 文件日志与级别重载
│   ├── locales/       # 翻译资源
│   └── common/        # 单位、格式化、时间、错误
├── tests/
└── benches/
```

完整目录与模块职责见架构文档第 5、13 节。

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

## 许可证

本项目采用 MIT 许可证，详见 [LICENSE](LICENSE)。

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- MARKDOWN LINKS & IMAGES -->
[rust-shield]: https://img.shields.io/badge/rust-1.95%2B-orange?logo=rust
[rust-url]: https://www.rust-lang.org/
[platform-shield]: https://img.shields.io/badge/platform-Windows%20%7C%20Linux-blue
[repo-url]: https://github.com/LeonardoTan19/taskmgr-tui
[status-shield]: https://img.shields.io/badge/status-alpha-yellow
[license-shield]: https://img.shields.io/badge/license-MIT-green
[license-url]: https://github.com/LeonardoTan19/taskmgr-tui/blob/main/LICENSE
