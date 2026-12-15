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
    <a href="docs/ARCHITECTURE.md">架构文档</a> · <a href="docs/KEYBINDINGS.md">按键手册</a> · <a href="CHANGELOG.md">更新记录</a>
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
    <li><a href="#许可证">许可证</a></li>
  </ol>
</details>

<!-- ABOUT THE PROJECT -->
## 关于项目

`taskmgr-tui` 是一款面向 Windows 和 Linux 的终端任务管理器。
你可以按 CPU 或内存占用查找进程，展开进程树查看父子关系，或在性能页查看整机资源的历史曲线。
它也支持管理服务和启动项、查看登录会话，以及在没有交互式终端时录制性能数据。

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

- Windows 或 Linux
- 从源码构建需要 Rust 1.95 及以上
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
cargo run                 # 正常运行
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

启动后默认进入进程页。按 `Tab` 依次查看性能、服务、启动项和登录会话。

```bash
taskmgr-tui                       # 正常运行
taskmgr-tui --readonly            # 只读查看，仍可录制
taskmgr-tui --lang zh-CN          # 使用中文界面
taskmgr-tui --config config.toml  # 指定配置文件
```

### 键盘操作

各页面按键功能与 `[keybindings]` 配置方式详见[按键手册](docs/KEYBINDINGS.md)。

### 性能录制

按 `o` 开始或停止系统录制。在进程页按 `O` 可同时录制选中的进程。
也可以直接在命令行录制，按 `Ctrl+C` 停止。

```bash
taskmgr-tui record --duration 30m --output run.jsonl
taskmgr-tui record --interval 500ms --process 1234
taskmgr-tui record --process-name game.exe
```

录制结果保存为 [JSONL](docs/ARCHITECTURE.md#jsonl-v1)，不会覆盖已有文件。
Linux 默认保存到 `$XDG_DATA_HOME/taskmgr-tui/recordings/`（通常在 `~/.local/share/` 下），
Windows 默认保存到 `%LOCALAPPDATA%\taskmgr-tui\recordings\`。
按名称录制时，如有重名进程，会选取最近启动的实例。分享前请检查文件中的进程名和可执行文件路径。

### 配置

按 `F3` 打开设置页，用 `←` / `→` 或 `Tab` / `Shift+Tab` 切换分类，用 `↑` / `↓` 选择设置项，按 `Enter` 开始编辑。
分类按 TOML 表生成，包括采样、录制、历史、安全、界面、日志和快捷键。
「快捷键」按 `[全局]`、`[列表]` 等标题分组显示，用上下键直接选择动作。按 `Enter` 替换主键，按 `Ins` 添加备用键，再按下新快捷键，无冲突时自动保存。按 `Del` 恢复当前动作的全部默认按键。分类切换、开始编辑、返回、选项切换、添加和恢复默认的按键都可在「快捷键」的「设置」分组中修改。等待时以浅灰色显示原按键。冲突时会显示占用该键的动作，可重新按键。录入时按 `Esc` 后按 `Enter` 可绑定 `Esc`，连按两次 `Esc` 可取消录入。
其他设置的选项用 `←` / `→` 切换，也可用空格切换到下一项，数值、时长和目录可用退格键删除后输入。
再次按 `Enter` 保存当前项并重载，按 `Esc` 取消编辑或返回原页面。
设置页展示配置文件中的值，未填写的项显示默认值。命令行参数仍优先，日志目录和保留天数重启后生效。

默认配置文件位于 Linux 的 `~/.config/taskmgr-tui/config.toml` 或 Windows 的
`%APPDATA%\taskmgr-tui\config.toml`。只需填写想修改的选项，保存后按 `R` 重载。

例如，让进程列表每两秒刷新一次，图表显示最近两分钟，并用 `/` 过滤列表。

```toml
[intervals]
processes = "2s"

[history]
window = "2m"

[keybindings.list]
filter = "/"
```

当前页按配置间隔采样，后台页的间隔加倍。录制期间，性能和进程页始终按配置间隔采样。
启动时配置文件损坏或安全项无效会进入只读模式，重载失败则保留原配置。`--readonly` 始终优先。

更多选项见[默认配置与快捷键](src/config/default.toml)和[配置说明](docs/ARCHITECTURE.md#9-配置)。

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
