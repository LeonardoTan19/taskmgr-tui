<div align="center">
  <h1>taskmgr-tui</h1>

  <p><strong>运行在终端里的 Windows 和 Linux 任务管理器</strong></p>

  <p>
    <a href="https://github.com/LeonardoTan19/taskmgr-tui/releases/latest"><strong>下载最新版本</strong></a> ·
    <a href="#安装">一键安装</a> ·
    <a href="#功能特性">功能特性</a>
  </p>

  <p>
    <a href="https://github.com/LeonardoTan19/taskmgr-tui/releases"><img src="https://img.shields.io/github/v/release/LeonardoTan19/taskmgr-tui?style=flat-square&amp;color=9254DE&amp;logo=github&amp;label=release" alt="最新版本"></a>
    <a href="https://github.com/LeonardoTan19/taskmgr-tui/releases"><img src="https://img.shields.io/github/downloads/LeonardoTan19/taskmgr-tui/total?style=flat-square&amp;color=1677FF&amp;label=downloads" alt="GitHub 发布下载量"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-81B950?style=flat-square" alt="MIT 许可证"></a>
  </p>

  <img src="docs/images/readme/processes.png" alt="进程按 CPU 占用排序，颜色深浅标出资源占用较高的应用和进程">
</div>

<a id="功能特性"></a>

## ✨ 功能特性

- **进程管理**　按资源占用排序，展开进程树，查看或结束进程。
- **性能监控**　实时查看 CPU、内存、磁盘、网络和 GPU 的负载曲线。
- **网络排查**　查找占用端口的进程，查看它的网络连接。
- **系统管理**　启停服务，管理启动项。
- <a id="性能录制"></a>**录制回放**　记录整机或单个进程的负载，[回放、对比时段或导出 CSV](docs/REPLAY.md)。

<a id="安装"></a>

## 📦 安装

从[GitHub Releases](https://github.com/LeonardoTan19/taskmgr-tui/releases/latest)的 下载适合你系统和架构的压缩包，或使用一键安装脚本：

<details>
<summary><strong>Linux 安装脚本</strong></summary>

```bash
curl -fsSL https://raw.githubusercontent.com/LeonardoTan19/taskmgr-tui/main/scripts/install.sh | sh
```

</details>

<details>
<summary><strong>Windows 安装脚本 · PowerShell</strong></summary>

```powershell
irm https://raw.githubusercontent.com/LeonardoTan19/taskmgr-tui/main/scripts/install.ps1 | iex
```

</details>

<details>
<summary><strong>Windows x64 · WinGet</strong></summary>

```powershell
winget install --id LeonardoTan19.taskmgr-tui --exact
```

</details>

<details>
<summary><strong>从源码构建（需要 Rust 1.95 或更高版本）</strong></summary>

```bash
git clone https://github.com/LeonardoTan19/taskmgr-tui.git
cd taskmgr-tui
cargo build --release --locked
```

</details>

## 🚀 快速开始

在终端中使用：

```bash
taskmgr-tui               # 打开进程页
taskmgr-tui --readonly    # 只读查看，仍可录制
taskmgr-tui --help        # 查看命令行选项
```
## 🛠 文档

想按进程名、端口或资源占用筛选列表？从[查询与过滤](docs/QUERY.md)里的示例开始。

要调整快捷键或刷新频率，可以查阅[按键手册](docs/KEYBINDINGS.md)和[默认配置](src/config/default.toml)。

[更新记录](CHANGELOG.md)列出了各版本的变化，[开发路线图](docs/ROADMAP.md)介绍接下来的计划。

## 🤝 贡献

欢迎[提交 issue](https://github.com/LeonardoTan19/taskmgr-tui/issues) 反馈问题，请附上操作系统、程序版本和复现步骤。

参与开发前，可以先了解[产品方向](docs/PRODUCT.md)和[架构设计](docs/ARCHITECTURE.md)。提交代码前请运行 `cargo test --locked --all-targets --all-features`。

## 许可证

本项目采用 [MIT 许可证](LICENSE)。
