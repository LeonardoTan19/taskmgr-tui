# taskmgr

taskmgr 是一个运行在终端里的跨平台任务管理器，支持 Windows 与 Linux。
界面基于 ratatui，采用多页签布局，提供进程查看与管理、系统性能监控、
服务管理、启动项与登录用户查看，并支持独立的性能录制模式。

> **项目状态：架构设计完成，代码尚未实现。**
> 架构基线见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)（v1.1.0）；
> 当前 `src/main.rs` 仅为占位程序。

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

- Rust 1.85 及以上（edition 2024）
- Windows 或 Linux

### 构建与运行

```bash
cargo build      # 构建
cargo run        # 运行（当前仅输出 Hello, world!）
cargo test       # 测试
```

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
