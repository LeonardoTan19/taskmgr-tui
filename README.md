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
    <a href="docs/ARCHITECTURE.md">架构文档</a> · <a href="docs/KEYBINDINGS.md">按键手册</a> · <a href="docs/ROADMAP.md">路线图</a> · <a href="CHANGELOG.md">更新记录</a>
  </p>
</div>

<!-- TABLE OF CONTENTS -->
<details>
  <summary>目录</summary>
  <ol>
    <li><a href="#关于项目">关于项目</a></li>
    <li><a href="#界面预览">界面预览</a></li>
    <li><a href="#安装">安装</a></li>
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

<!-- SCREENSHOTS -->
## 界面预览

![进程页](docs/screenshots/processes.png)

*进程页：按 CPU 或内存查找进程，展开进程树查看父子关系。*

![性能页](docs/screenshots/performance.png)

*性能页：查看整机与各核心的历史曲线。*

![设置：采样周期](docs/screenshots/settings-intervals.png)

*设置：调整各页面的采样间隔。*

![设置：快捷键](docs/screenshots/settings-keybindings.png)

*设置：查看和自定义快捷键。*

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- GETTING STARTED -->
## 安装

**一键安装（推荐）**

Linux / WSL：

```bash
curl -fsSL https://raw.githubusercontent.com/LeonardoTan19/taskmgr-tui/main/scripts/install.sh | sh
```

Windows PowerShell：

```powershell
irm https://raw.githubusercontent.com/LeonardoTan19/taskmgr-tui/main/scripts/install.ps1 | iex
```

也可以从 [Releases](https://github.com/LeonardoTan19/taskmgr-tui/releases) 下载适合你系统和架构的压缩包。

<details>
<summary>从源码构建与测试（需要 Rust 1.95 或更高版本）</summary>

```bash
git clone https://github.com/LeonardoTan19/taskmgr-tui.git
cd taskmgr-tui
cargo build --release --locked
cargo test --locked --all-targets --all-features
```

</details>

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- USAGE -->
## 使用

在终端中启动后，按 `Tab` 切换页面，按 `q` 退出。

```bash
taskmgr-tui               # 打开进程页
taskmgr-tui --readonly    # 只读查看，仍可录制
taskmgr-tui --help        # 查看命令行选项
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

录制结果保存为 [JSONL v2](docs/ARCHITECTURE.md#jsonl-v2)，不会覆盖已有文件。
Linux 默认保存到 `$XDG_DATA_HOME/taskmgr-tui/recordings/`（通常在 `~/.local/share/` 下），
Windows 默认保存到 `%LOCALAPPDATA%\taskmgr-tui\recordings\`。
按名称录制时，如有重名进程，会选取最近启动的实例。分享前请检查文件中的进程名和可执行文件路径。

开发版支持[录制回放、区间对比与 CSV 导出](docs/REPLAY.md)。

### 配置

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
