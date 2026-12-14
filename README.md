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

项目当前实现到第二个里程碑：进程页与性能页可用，后续将补充进程树、服务、
启动项、登录会话、语言切换、配置热重载和录制。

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
- 交互式终端（程序使用备用屏幕、raw mode 和定时刷新）

### 构建

```bash
git clone https://github.com/LeonardoTan19/taskmgr-tui.git
cd taskmgr-tui
cargo build --release
```

运行：

```bash
cargo run -- --readonly   # 只读查看
cargo run                 # 允许确认后结束进程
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

启动后默认进入进程页，按 `Tab` 切换到性能页。

```bash
taskmgr-tui                 # 正常运行
taskmgr-tui --readonly      # 只读模式
taskmgr-tui --config <路径> # 指定配置文件
```

进程列表按 PID 升序排列，默认每秒刷新一次。CPU 按整机归一，缺少上一轮采样时显示 `—`。
Linux 通过 pidfd 请求进程退出，内核不支持时拒绝操作。Windows 使用进程句柄强制终止。
未保存的工作可能丢失。

### 键盘操作

| 按键 | 操作 |
|---|---|
| `Tab` 或 `Shift+Tab` | 切换进程页和性能页 |
| `↑` / `↓` 或 `k` / `j` | 移动选中行 |
| `PgUp` / `PgDn`、`Home` / `End` | 进程页翻页、性能页跳到相邻类别，或跳到首尾 |
| `F5` 或 `r` | 请求刷新当前页的数据 |
| `Del` 或 `x` | 打开结束进程确认框 |
| `y`、`n` 或 `Esc` | 确认，或取消 |
| `q`、`Ctrl+C` | 正常退出，弹窗内可用 `Ctrl+C` 退出 |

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

[history]
points = 300

[safety]
readonly = false
```

采样间隔支持整数加 `ms`、`s` 或 `m`，最小 250ms。`points` 是每个性能域保留的最大样本数。
配置文件无法读取、格式错误或安全项无效时启动为只读；默认路径无文件时使用内置配置。
`--readonly` 优先于文件设置。当前版本结束进程始终要求确认。

性能页的速率由相邻采样的累计字节数和实际时间差计算。
首次采样、计数器重置或硬件缺少指标时显示 `—`。

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- ROADMAP -->
## 路线图

- [x] 里程碑 1：终端生命周期 + 单页签进程列表
- [x] 里程碑 2：分域采样 + Store/History + 性能页
- [ ] 里程碑 3：页签框架 + 进程树（排序/过滤缓存、折叠、详情、结束进程树）
- [ ] 里程碑 4：服务、启动项、登录会话（原生 sources、写操作与权限错误分类）
- [ ] 里程碑 5：配置、主题、键位、i18n、日志（热重载、语言切换、日志文件与采样线程健康）
- [ ] 里程碑 6：录制（headless `taskmgr-tui record`、TUI 启停、JSONL、进程级录制）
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
│   ├── i18n/          # 语言选择与运行时切换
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
