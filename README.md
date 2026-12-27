<div align="center">
  <h1>taskmgr-tui</h1>

  <p>
    以 Windows 任务管理器为功能参照，面向 Windows 和 Linux 终端。<br>
    定位高负载进程，查看资源趋势与网络连接，管理服务和启动项。
  </p>

  <p>
    <a href="docs/PRODUCT.md"><strong>产品方向</strong></a> ·
    <a href="docs/ARCHITECTURE.md"><strong>架构文档</strong></a> ·
    <a href="docs/KEYBINDINGS.md"><strong>按键手册</strong></a> ·
    <a href="docs/QUERY.md">查询与过滤</a> ·
    <a href="docs/ROADMAP.md"><strong>路线图</strong></a> ·
    <a href="CHANGELOG.md"><strong>更新记录</strong></a> ·
    <a href="https://github.com/LeonardoTan19/taskmgr-tui/issues">报告问题</a>
  </p>

  <p>
    <a href="https://github.com/LeonardoTan19/taskmgr-tui/releases"><img src="https://img.shields.io/github/v/release/LeonardoTan19/taskmgr-tui?style=flat-square&amp;color=9254DE&amp;logo=github&amp;label=release" alt="最新版本"></a>
    <a href="https://github.com/LeonardoTan19/taskmgr-tui/releases"><img src="https://img.shields.io/github/downloads/LeonardoTan19/taskmgr-tui/total?style=flat-square&amp;color=1677FF&amp;label=downloads" alt="GitHub 发布下载量"></a>
    <a href="https://github.com/LeonardoTan19/taskmgr-tui/stargazers"><img src="https://img.shields.io/github/stars/LeonardoTan19/taskmgr-tui?style=flat-square&amp;color=B88718&amp;label=stars" alt="GitHub stars"></a>
    <a href="https://github.com/LeonardoTan19/taskmgr-tui/commits"><img src="https://img.shields.io/github/last-commit/LeonardoTan19/taskmgr-tui?style=flat-square&amp;color=389E8D&amp;label=last%20commit" alt="最近提交"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-81B950?style=flat-square" alt="MIT 许可证"></a>
  </p>

  <img src="docs/images/readme/processes.png" alt="进程页按 CPU 占用降序显示应用组和进程，右侧以蓝色深浅标示 CPU 和内存占用">
  <p>Windows 应用分组视图 · 112×26 · Ratatui 渲染的示例数据</p>
</div>

## ✨ 功能特性

- 🧭 **查找进程。** 按 CPU 或内存占用排序，过滤列表，切换视图，按 `Enter` 打开[进程详情](docs/KEYBINDINGS.md#完整进程详情)查看命令行、性能历史和连接。在连接栏按 `c` 可复制所选端点的完整地址和归属信息。
- 🌲 **看清进程树。** 展开或折叠父子进程，按列排序，结束单个进程或整棵进程树。
- 📈 **盯住整机性能。** 查看 CPU、内存、磁盘、网络与 GPU 的当前指标和历史曲线。在性能页按 `i` 打开[系统信息](docs/KEYBINDINGS.md#系统信息)，选中设备，按 `Enter` 跳到对应曲线。
- 🧰 **管理系统状态。** 查看并启停服务，按来源和作用域筛选[启动项](docs/KEYBINDINGS.md#启动项页)，查看登录会话。
- 🎬 **离线录制性能。** 在交互式终端里按 `o` 录制，也可以用命令行录制为 JSONL，支持回放、区间对比与 CSV 导出。
- ⚙️ **按需配置。** 调整各页面采样间隔、历史窗口与快捷键，支持 Linux 和 Windows。

## 📦 安装

从 [GitHub Releases](https://github.com/LeonardoTan19/taskmgr-tui/releases) 下载适合你系统和架构的压缩包，或使用一键安装脚本：

<details>
<summary><strong>Linux / WSL</strong></summary>

```bash
curl -fsSL https://raw.githubusercontent.com/LeonardoTan19/taskmgr-tui/main/scripts/install.sh | sh
```

</details>

<details>
<summary><strong>Windows · PowerShell</strong></summary>

```powershell
irm https://raw.githubusercontent.com/LeonardoTan19/taskmgr-tui/main/scripts/install.ps1 | iex
```

</details>

<details>
<summary><strong>从源码构建与测试（需要 Rust 1.95 或更高版本）</strong></summary>

```bash
git clone https://github.com/LeonardoTan19/taskmgr-tui.git
cd taskmgr-tui
cargo build --release --locked
cargo test --locked --all-targets --all-features
```

</details>

## 🚀 快速开始

在终端中启动后，按 `Tab` 切换页面，按 `q` 退出。

```bash
taskmgr-tui               # 打开进程页
taskmgr-tui --readonly    # 只读查看，仍可录制
taskmgr-tui --help        # 查看命令行选项
```

窗口达到 80×18 时，左侧显示页面导航。点击进程页顶部搜索框或按 `f` 过滤，点击 CPU 或内存上方的整机百分比即可排序。资源列默认按占用着色，可在设置中关闭。

各页面按键功能与 `[keybindings]` 配置方式详见[按键手册](docs/KEYBINDINGS.md)。

实时监控时按 `?` 或点击底栏的「帮助」查看当前页操作。用方向键选择，按 `Enter` 执行，按 `Esc` 返回。

<a id="性能录制"></a>

## 🎬 性能录制

按 `o` 开始或停止系统录制，录制期间顶部显示 `● REC` 和时长。也可以用命令行录制：

```bash
taskmgr-tui record --duration 30m --output run.jsonl
taskmgr-tui record --process-name game.exe
```

结果保存为 [JSONL v2](docs/ARCHITECTURE.md#jsonl-v2)，默认存放在用户数据目录下的
`taskmgr-tui/recordings/`。回放、区间对比与 CSV 导出见[录制回放](docs/REPLAY.md)。

## ⚙️ 配置

按 `F3` 打开设置，首页可修改语言、主题和进程视图。按一次 `←` 进入「高级设置」，可以调整采样间隔、后台倍率、日志级别、日志目录、保留天数和快捷键。日志目录和保留天数在重启后生效。

配置文件位于 Linux 的 `~/.config/taskmgr-tui/config.toml` 或 Windows 的
`%APPDATA%\taskmgr-tui\config.toml`。只需填写想修改的选项，保存后按 `R` 重载：

```toml
[intervals]
processes = "2s"
services = "on_demand:10s"
sessions = "on_demand:30s"
startup = "on_demand"
background_multiplier = 2

[history]
window = "2m"

[keybindings.list]
filter = "/"
```

服务、登录会话和启动项可以分别选择刷新方式。上例列出了这三项的默认值。

| 间隔示例 | 刷新方式 |
| --- | --- |
| `"on_demand"` | 进入页面、手动刷新或操作完成时更新 |
| `"on_demand:5s"` | 额外在页面打开时每 5 秒刷新，离开后暂停定时刷新 |
| `"5s"` | 前台每 5 秒刷新，后台间隔乘以 `background_multiplier` |

GPU 默认使用 `gpus = "1s"`，在后台持续采样，以便切回性能页时查看完整曲线。想降低后台开销，可以在 `[intervals]` 下设置 `gpus = "on_demand:1s"`，仅在性能页（含系统信息）或录制期间采样。暂停期间曲线留空，恢复后的第一次采样用于建立利用率基线。GPU 需要指定时长。

全部选项见[默认配置与快捷键](src/config/default.toml)和[配置说明](docs/ARCHITECTURE.md#9-配置)。

## 🛠 文档

- [架构文档](docs/ARCHITECTURE.md)：模块划分、采样与存储设计、JSONL v2 格式。
- [按键手册](docs/KEYBINDINGS.md)：各页面快捷键与自定义按键配置。
- [录制回放](docs/REPLAY.md)：回放、区间对比与 CSV 导出。
- [产品方向](docs/PRODUCT.md)说明与 Windows 任务管理器的功能对照和界面设计取舍。
- [开发路线图](docs/ROADMAP.md)跟踪下一步任务、里程碑和验收进度。

## 🤝 贡献

发现问题请[提交 issue](https://github.com/LeonardoTan19/taskmgr-tui/issues)，并附上系统、版本与复现步骤。
提交改动前请先运行测试：

```bash
cargo test --locked --all-targets --all-features
```

## 📄 许可证

本项目采用 MIT 许可证，详见 [LICENSE](LICENSE)。
