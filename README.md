# taskmgr

taskmgr 是一个面向 Windows 与 Linux 的终端任务管理器。当前已实现前两个里程碑。
进程页显示 PID、CPU 和内存占用，支持确认后结束单个进程。
性能页展示整机与各逻辑核心、内存与交换区、磁盘、网络及 GPU 的当前指标和历史图表。

架构基线见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)（v1.1.1）。
下表列出完整规划。进程树、服务管理、语言切换、配置热重载和录制将在后续里程碑实现。

## 功能规划

| 模块 | 能力 |
|---|---|
| 进程 | 进程列表、CPU/内存指标、基于 PPID 的进程树、排序与过滤、结束进程/进程树 |
| 性能 | CPU、内存、磁盘、网络、GPU 实时使用率与历史曲线 |
| 服务 | 服务/守护进程查看与启停（Windows SCM / Linux systemctl） |
| 启动项 | 启动项查看与开关（注册表 + Startup 文件夹 / XDG autostart） |
| 用户 | 登录会话与登录用户查看 |
| 录制 | CLI 或 TUI 启停，输出 JSONL，用于游戏或测评期间记录系统占用 |
| 通用 | 中英文界面、主题、键位自定义、只读模式、文件日志 |

## 技术栈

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

## 快速开始

### 环境要求

- Rust 1.95 及以上（当前锁定的 sysinfo 依赖要求）
- Windows 或 Linux

### 构建与运行

```bash
cargo build
cargo run -- --readonly   # 只读查看
cargo run                 # 允许确认后结束进程
cargo test
```

请在交互式终端中运行。进程列表按 PID 升序排列，默认每秒刷新一次。
CPU 按整机归一，缺少上一轮采样时显示 `—`。

| 按键 | 操作 |
|---|---|
| `Tab` 或 `Shift+Tab` | 切换进程页和性能页 |
| `↑` / `↓` 或 `k` / `j` | 移动选中行 |
| `PgUp` / `PgDn`、`Home` / `End` | 进程页翻页、性能页跳到相邻类别，或跳到首尾 |
| `F5` 或 `r` | 请求刷新当前页的数据 |
| `Del` 或 `x` | 打开结束进程确认框 |
| `y`、`n` 或 `Esc` | 确认，或取消 |
| `q`、`Ctrl+C` | 正常退出，弹窗内可用 `Ctrl+C` 退出 |

Linux 通过 pidfd 请求进程退出，内核不支持时拒绝操作。Windows 使用进程句柄强制终止。
未保存的工作可能丢失。程序会保护自身、PID 0 和 PID 1，无法核验身份时也会拒绝操作。

### 性能采样与配置

进程、系统、磁盘、网络和 GPU 独立采样，切换页签不暂停历史记录。
性能页可用 `PgDn` 跳过所有核心，或用方向键逐个查看设备。
速率由相邻采样的累计字节数和实际时间差计算。首次采样、计数器重置或硬件缺少指标时显示 `—`。

启动时读取 Linux 的 `~/.config/taskmgr/config.toml` 或 Windows 的 `%APPDATA%\taskmgr\config.toml`。
也可以用 `cargo run -- --config <路径>` 指定文件。当前支持以下设置，
以下示例与[内置默认值](src/config/default.toml)一致。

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
配置文件无法读取、格式错误或安全项无效时启动为只读，默认路径无文件时使用内置配置。
`--readonly` 优先于文件设置。当前版本结束进程始终要求确认。

## 文档

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) —— 架构设计基线：分层与依赖、
  模块职责、数据流、采样模型、录制格式、配置、测试策略与里程碑。
- [docs/README.md](docs/README.md) —— 文档索引与维护约定。

架构文档是实现和目录结构的依据：**实现与文档冲突时，先更新文档，再修改代码。**

## 目录结构（规划）

```text
taskmgr/
├── Cargo.toml
├── README.md
├── config.example.toml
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

## 开发约定

- **单向数据流**：`sources` → `collect` → `store/history` → `ui`，
  UI 不直接调用采集或系统调用。
- **平台差异只出现在 `src/sources/`**；终端差异由 crossterm 收敛在 `terminal/`。
- **不使用 async**：线程 + 不可变快照 + 通道。
- **页签只读快照**：应用层传入固定帧视图，页签按已显示帧处理输入。
- **写操作与采样分离**：结束进程、服务启停等由 `commands/` 的独立执行线程处理。

## 里程碑

1. 终端生命周期 + 单页签进程列表：sysinfo 采集、原生进程身份核验、命令执行、确认与只读模式。
2. 分域采样 + Store/History + 性能页：CPU、内存、磁盘、网络、GPU。
3. 页签框架 + 进程树：排序/过滤缓存、折叠、详情、结束进程树。
4. 服务、启动项、登录会话：原生 sources、写操作与权限错误分类。
5. 配置、主题、键位、i18n、日志：热重载、语言切换、日志文件与采样线程健康。
6. 录制：headless `taskmgr record`、TUI 启停、JSONL、进程级录制。
7. 跨模块回归、文档核对、Windows 交叉检查与性能调优。

每个里程碑同步完成相关测试与 Windows 目标检查。
