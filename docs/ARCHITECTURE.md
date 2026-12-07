# taskmgr 架构设计

> 文档版本：v1.0.0
> 最后更新：2026-12-07
> 状态：设计基线
> 约定：实现与本文档冲突时，先更新文档，再修改代码。

## 1. 概述

taskmgr 是一个运行在终端里的跨平台任务管理器，支持 Windows 与 Linux。
界面基于 ratatui，输入与终端控制基于 crossterm，采用多页签布局，
提供进程查看与管理、系统性能监控、服务管理、启动项和登录用户查看，
并支持独立的性能录制模式，用于游戏或测评期间记录系统占用。

系统数据主要由 sysinfo 采集；sysinfo 未覆盖的服务、启动项、登录会话
由平台原生实现补充。所有与操作系统相关的系统调用集中在 `sources/`。

本文档描述项目的分层结构、模块职责、数据流、扩展方式与关键设计取舍。
它是目录结构决策的依据：新增代码时应先确认它属于哪一层。

## 2. 设计目标与非目标

### 目标

- 一套代码同时运行于 Windows 与 Linux。
- 多页签界面，页签之间低耦合，可独立开发与测试。
- 平台差异被收敛在 `sources/`，业务与 UI 代码不感知操作系统。
- 分域采样：不同数据源可以配置不同的刷新频率。
- 采集与渲染解耦，界面在采集变慢时仍然流畅。
- 进程页支持基于 PPID 的父子树。
- 支持 TUI 之外的性能录制：CLI 或 TUI 启动，手动停止，输出 JSONL。
- 中英文界面、文件日志、只读模式。
- 结构可预测：新增页签或数据源只改固定的几处文件。

### 非目标（本版本不做）

- 不做 GUI / Web / 远程监控，仅本机 TUI 与本地录制。
- 不做运行时插件加载（动态库 / WASM）；扩展通过编译期模块与 trait 完成。
- 不把录制文件回放进 TUI 图表；录制是独立的会话文件，v1 只写不读。
- 不引入 async 运行时，采用“线程 + 不可变快照 + 通道”。
- 不做硬件温度、风扇、电压等传感器展示（GPU 温度也不做）。
- 不实现 Windows 任务管理器式的“按应用/窗口分组”；
  进程树只表达 PPID 父子关系。

## 3. 核心原则

1. **单向数据流**

   `sources` → `collect` → `store/history` → `ui`。
   数据只朝一个方向流动；UI 不直接调用采集或系统调用。
   录制器是 store 的只读消费者，不参与采样。

2. **平台差异只出现在 `sources/`**

   系统数据相关的 `#[cfg(target_os = ...)]` 或 `#[cfg(windows)]` 只允许出现在
   `sources/`。终端差异由 crossterm 收敛在 `terminal/`。

3. **页签只读快照**

   页签自身只维护 UI 状态（选中行、排序键、过滤词、折叠状态、滚动位置），
   业务数据一律来自 `collect/store`。

4. **页签之间不横向引用**

   `processes` 不依赖 `performance`。共享内容下沉到 `ui/widgets` 或
   `collect/store`。

5. **写操作与读操作分离**

   读操作由各采样线程执行，拥有自己的 source 实例；
   结束进程、启停服务、切换启动项等写操作由独立命令执行线程处理，
   该线程自行构造 source，不复用采样线程的可变状态。

6. **状态显式化**

   应用状态、页签状态、弹窗状态、输入焦点、录制状态都有明确归属，
   不使用隐藏的全局可变状态。

7. **不可变快照发布**

   发生变化的域发布新的 `Arc`，未变化的域复用旧 `Arc`；
   已发布的域数据不再原地修改。页签缓存以 `Arc::ptr_eq` 判断失效，
   不使用全局递增 revision。

8. **不使用 async**

   并发模型固定且规模很小：每个采样组一个线程、一个命令执行线程、
   可选的录制线程、一个 UI 线程。线程 + 通道足够，不引入运行时。

## 4. 分层与依赖

| 层 | 目录 | 职责 | 允许依赖 |
|---|---|---|---|
| 入口层 | `main.rs`, `cli.rs` | 参数解析、初始化、选择 TUI / 录制模式 | 所有层 |
| 应用层 | `app/` | 全局状态、页签注册、主循环、动作分发、键位映射、录制控制 | `core`, `config`, `collect`, `record`, `ui`, `i18n`, `events`, `common` |
| 配置层 | `config/` | 配置定位、加载、默认值、主题原始值 | `common` |
| 领域层 | `core/` | 纯数据类型、全局动作枚举，无 IO | `common` |
| 数据源层 | `sources/` | sysinfo 适配、平台原生数据源、写操作 | `core`, `common` |
| 调度层 | `collect/` | 分域采样、差分、历史、共享快照、命令队列 | `core`, `sources`, `common` |
| 记录层 | `record/` | 会话录制、JSONL 格式、headless 入口 | `core`, `collect`, `config`, `common` |
| 渲染层 | `ui/` | 布局、组件、页签绘制、页面契约 | `core`, `config`, `collect`, `i18n`, `common` |
| 事件层 | `events/` | 输入、定时、命令结果与通知的合并 | `crossterm`, `core`, `collect`, `common` |
| 终端层 | `terminal/` | raw mode、备用屏幕、恢复、panic hook | `crossterm` |
| 国际化层 | `i18n/` | 语言选择、rust-i18n 初始化、运行时切换 | 无 |
| 通用层 | `common/` | 格式化、单位、时间、错误 | 无 |

依赖方向必须是自上而下或同层内的单向引用，禁止出现环：

```text
main ──> app ──> ui ──────────────> core ──> common
 │        │       │                  ▲
 │        │       └──> collect ──> sources
 │        ├──> record ──> collect
 │        ├──> config ──> common
 │        ├──> i18n
 │        └──> events ──> crossterm
 ├──> terminal ──> crossterm
 └──> record（headless 模式）
```

关键约束：

- `sources` 是唯一允许出现系统平台条件编译的层。
- `events` 不依赖 `app`；它只产出输入、tick、命令结果等事件，
  按键到动作的转换由 `app/keymap.rs` 完成，避免 `app ↔ events` 环。
- `ui` 不依赖 `app`、`sources`、`record`，只读 `collect/store`、
  `config` 与 `i18n`。
- `record` 不依赖 `ui`；TUI 的录制启停由 `app` 控制，
  录制状态存放在应用状态中供状态栏读取。
- 主循环由 `app/run.rs` 持有，`main.rs` 只做初始化与模式选择。

## 5. 模块职责

### 5.1 `core/`

统一的领域模型，全部是纯数据结构与枚举，不包含 IO。

| 文件 | 内容 |
|---|---|
| `action.rs` | 全局动作枚举 `Action` |
| `process.rs` | 进程条目、进程状态、进程身份 `ProcessKey` |
| `system.rs` | 整机 CPU、内存、交换区快照 |
| `disk.rs` | 分区、容量、磁盘 IO |
| `network.rs` | 网络接口、地址、收发速率 |
| `gpu.rs` | GPU 标识、使用率、显存 |
| `service.rs` | 服务/守护进程条目及其运行状态 |
| `startup.rs` | 启动项条目 |
| `user.rs` | 登录会话与登录用户 |
| `metrics.rs` | 时间序列点、采样时间戳 |

跨平台类型约定：

- PID、PPID 统一为 `u32`，缺失用 `Option`。
- 进程身份使用 `ProcessKey { pid, start_time }`，不能只用 PID；
  PID 会复用，折叠状态与选中行必须能区分先后两个进程。
- 容量、速率统一为字节数与每秒字节数。
- 百分比统一为 `f32`，范围 0–100：
  - 系统 CPU、GPU 使用率天然是 0–100。
  - 进程 CPU 采用**整机归一**：sysinfo 的值可能超过 100，
    展示前除以逻辑核数，使其落在 0–100。
- 时间：
  - 展示与历史点使用 `SystemTime`；
  - 计算刷新间隔、速率使用单调时钟 `Instant`。
- 全局 `Action` 放在 `core/action.rs`，使 `app`、`ui`、`events`
  都能依赖它而不形成环。

### 5.2 `sources/`

数据源层，负责“从哪里读取系统数据”和“如何执行写操作”。

> 原文档中该层叫 `platform/`。引入 sysinfo 后，大部分实现是跨平台适配，
> 真正与平台强相关的只剩服务、启动项、登录会话，因此改名为 `sources/`。

目录结构：

```text
sources/
├── { mod, traits, factory, error }
├── sysinfo/  { mod, system, process, disk, network, gpu }
├── linux/    { mod, service, startup, session }
└── windows/  { mod, service, startup, session }
```

按数据域拆分的 trait：

- `ProcessSource`：进程列表、结束进程。
- `SystemSource`：CPU、内存。
- `DiskSource`、`NetworkSource`：存储与网络。
- `GpuSource`：GPU 使用率与显存。
- `ServiceSource`：服务列举与启停。
- `StartupSource`：启动项列举与开关。
- `SessionSource`：登录会话。

约定：

- trait 方法返回 `Result<_, SourceError>`；错误分类为
  `Unavailable`、`Denied`、`Unsupported`、`Io` 等，供 UI 给出不同提示。
- 某个平台暂不支持某类数据时，返回 `Unsupported` 或空结果，
  不终止程序。
- 每个采样线程在自身内部通过 `factory` 构造 source；
  不要把 source 从主线程移动到采样线程。
  这既避免共享可变状态，也规避 sysinfo 类型的 `Send` 限制。
- **GPU 是特例**：`sysinfo::Gpus` 是 `!Send + !Sync`，不能放进跨线程
  trait object。GPU 采样线程在自己的闭包里构造并持有 `Gpus`，
  对外只发布纯数据 `GpuInfo`；factory 提供的是 GPU 线程入口，
  而不是已构造的 boxed source。

sysinfo 覆盖情况：

| 数据 | sysinfo | 补充实现 |
|---|---|---|
| CPU / 内存 | 是 | — |
| 进程列表、父子关系、CPU、内存 | 是 | — |
| 进程命令行、可执行文件、cwd | 是（受权限限制） | — |
| 结束进程 | 是（`kill` / `kill_with` / `kill_and_wait`） | — |
| 磁盘容量与 IO | 是 | — |
| 网络接口与流量 | 是 | — |
| GPU 使用率与显存 | 是（部分平台/驱动可能返回 `None`） | — |
| 服务 | 否 | Windows SCM / Linux systemctl |
| 启动项 | 否 | 注册表 + Startup 文件夹 / XDG autostart |
| 登录会话 | 否 | Windows WTS / Linux utmp |

原生实现要点：

- Linux 服务：调用 `systemctl` 子进程，参数数组，不经过 shell；
  设置 `LC_ALL=C`、`--no-pager`、`--no-legend`、`--plain`，
  `stdin` 置空，操作设超时；输出解析函数与 IO 分离，便于用 fixtures 测试。
- Windows 服务：通过 `windows-rs` 操作 Service Control Manager。
- Linux 启动项：XDG autostart（`~/.config/autostart`、
  `/etc/xdg/autostart`）；systemd user units 留待后续。
- Windows 启动项：注册表 Run 键与 Startup 文件夹。
- Linux 登录会话：utmp；Windows：WTS 会话枚举。
- 权限不足必须归类为 `Denied`，不能静默失败，也不能用 shell 拼接命令。

### 5.3 `collect/`

把“读取系统信息”变成“可被 UI 消费的快照”。

- `sampler.rs`：分域采样线程与调度。
- `snapshot.rs`：一次采样的聚合产物，是 UI 的唯一当前数据来源。
- `diff.rs`：速率与 CPU 归一化。
- `history.rs`：固定长度环形缓冲，保存最近 N 个点供图表使用。
- `store.rs`：跨页签共享的最新快照与历史。
- `command.rs`：写操作命令、执行队列与结果。
- `process_ops.rs`：结束进程、结束进程树等操作的执行与结果映射。

#### 分域采样

每个刷新组一个线程，各自维护下一次到期时间：

| 采样组 | 负责 | 默认间隔 | 实现 |
|---|---|---|---|
| system | CPU、内存 | 1s | 独立 `System` 实例 |
| processes | 进程列表与进程指标 | 1s | 独立 `System` 实例 |
| disks | 磁盘容量、磁盘 IO | 2s | `Disks` |
| networks | 接口、流量 | 1s | `Networks` |
| gpus | GPU 使用率、显存 | 1s | `Gpus`（线程内持有） |
| services | 服务 | 10s | 原生 |
| startup + sessions | 启动项、登录会话 | 60s / 30s | 原生 |

- CPU 与进程使用两个独立的 `System` 实例：
  `refresh_processes` 可能较慢，不能拖慢 CPU 曲线。
- 每个采样线程拥有自己的控制通道，接收
  `SetInterval`、`RefreshNow`、`Stop`。
- 间隔在配置中按域设置；低于下限时钳制并记录 warning：
  - system / processes / gpus ≥ 250ms
    （sysinfo CPU 差分要求约 200ms 的最小间隔）；
  - disks / networks ≥ 250ms；
  - services ≥ 1s；
  - startup / sessions ≥ 5s。
- 首次采样时 CPU、进程 CPU、GPU 使用率不可用，
  展示占位符而不是 0。
- 如果两次采样的时间差异常（休眠、挂起、时钟调整），
  丢弃该点或按异常处理，避免图表出现尖峰。

#### Store 与快照

```rust
pub struct Store {
    inner: RwLock<Snapshot>,
}

pub struct DomainView<T> {
    pub data: Option<Arc<T>>,
    pub sampled_at: Option<SystemTime>, // 最近一次成功采样的时间
    pub state: SampleState,
}

pub enum SampleState { Pending, Ready, Failed(SourceErrorKind), Stopped }
```

`Snapshot` 的 system、processes、disks、networks、gpus、services、startup、sessions 字段分别使用对应类型的 `DomainView<T>`。生产者在锁外构造数据，在短写锁内一起发布值、时间和状态。`Store::view()` 在同一读锁内取得一致视图；排序、过滤和绘制不持锁。

- 首次采样前状态为 `Pending`，数据和时间均为空。成功后发布新 `Arc`、成功时间和 `Ready`；空列表也是成功，首次 CPU 差分缺值不表示域失败。
- 失败时发布 `Failed`，异常退出时发布 `Stopped`，均保留上次成功的数据与时间，不把旧值追加到历史。此前没有成功数据时显示原因，而不显示空表。
- 排序和过滤缓存依赖数据 `Arc` 与页面参数；状态变化只触发重绘。已有旧值时显示“上次更新于 N 秒前”，用最近成功时保存的单调时钟计算时长，在显示的秒数变化时重绘。

#### 历史

- 图表需要时间序列，但不需要快照队列。
- 每个采样线程把本域的点追加到对应的环形缓冲：
  `Sample { at: SystemTime, value: f32/u64 }`。
- 每条序列自带时间戳；不同域频率不同，不能按下标对齐。
- 容量由配置 `[history].points` 控制，默认 300 点。
- 历史由生产者写入，UI 只读；即使 UI 忙、切页签或暂停重绘，
  历史点也不会丢失。

#### 差分与速率

- sysinfo 为磁盘、网络、进程磁盘 IO 提供“自上次刷新”的增量；
  速率 = 增量 / 实际 `Instant` 间隔。
- 进程 CPU 使用率除以逻辑核数，统一为整机 0–100。
- 系统 CPU 直接使用 sysinfo 的 0–100 整机值。
- 差分与归一化逻辑集中在 `diff.rs`，便于单元测试。

#### 命令与写操作

```rust
pub enum Command {
    KillProcess { target: ProcessKey, force: bool },
    KillProcesses { targets: Vec<ProcessKey>, force: bool },
    ServiceAction { name: String, action: ServiceAction },
    StartupToggle { key: StartupKey, enable: bool },
}
```

写命令队列有界，满时立即报告未入队。执行器串行执行，每个操作有截止时间。执行器通过 `sources` 核对进程身份；平台支持稳定句柄时，用同一句柄完成验证、执行与等待。不能可靠确认身份时拒绝操作，不退回为仅按 PID 执行。已退出或身份不符的目标跳过；批量结果分别统计成功、跳过、取消与失败。观察到目标状态变化后才报告成功，并通知对应采样组刷新。每条已接收命令都有明确结果，包括退出时的取消。

### 5.4 `record/`

独立的性能录制层。它不是 TUI 历史曲线的持久化，而是“一次录制 = 一个会话文件”。

- `recorder.rs`：录制线程、读取 store、启停控制。
- `format.rs`：JSONL v1 的 header / sample / footer 定义与写入。
- `headless.rs`：CLI 录制入口。

基本行为：

- 录制线程按 `[record].interval` 从 `Store::view()` 取最新值写盘；
  不参与采样，不拖慢采样线程。
- 每个域的数据带 `sampled_at`；如果录制间隔快于某个域的刷新间隔，
  该域的值会被重复记录，分析时可依据 `source_t` 判断。
- 支持只录制系统指标，也支持附加一个目标进程。
- 输出格式固定为 JSONL，不提供 CSV。
- 不做回放，不把录制文件读入 TUI 图表。

#### 录制内容

默认系统级：

- CPU：整机使用率、每核使用率。
- 内存：used / total / available、swap used / total。
- 磁盘：每个磁盘的读/写速率，可选容量占用。
- 网络：每个接口的收/发速率。
- GPU：每个 GPU 的使用率、显存 used / total；不可得字段写 `null`。

进程级（可选）：

- 目标进程的身份：`pid`、`start_time`、`name`、`exe`。
- CPU（整机归一）、内存、虚拟内存。
- 进程磁盘读/写速率（sysinfo 可用时）。
- 目标进程消失后，后续记录的 `process` 字段为 `null`，录制继续。

#### 目标进程选择

- CLI：`--process <pid>` 或 `--process-name <name>`。
- TUI：在进程页提供“录制选中进程”动作，或使用当前选中进程。
- 按 PID：固定绑定；进程退出后不再重新绑定。
- 按名称：开始时精确匹配进程名或 exe 文件名；多个匹配时选择
  `start_time` 最新者；未找到则启动失败；退出后不自动重新绑定。
- 录制中每行都写入目标进程的身份，避免 PID 复用造成误读。

#### JSONL v1

UTF-8，每个物理行是一个完整 JSON 对象。正常会话由 header、零条或多条 sample 和 footer 组成；异常中断可以没有 footer，此前完整的行仍可解析。

`domains` 列出启用域；未启用的域不写。`t` 是读取 Store 的时间，各域的 `source_t` 是最近成功的采样时间。绝对时间（包括 `start_time`）统一为 UTC epoch 毫秒，换算不提高底层精度。域状态为 `pending`、`ready`、`failed` 或 `stopped`；从未成功时数据和 `source_t` 为 `null`，失败或停止保留旧数据与原时间。列表域成功但为空时 `items` 为 `[]`；单项指标不可用写 `null`。

目标身份固定在 header；`process_meta` 保存进程域状态和时间。只有成功刷新才能判定目标消失，之后 `process` 为 `null`，不重新绑定。`seq` 从 1 连续编号；`samples` 统计成功写入的样本，`dropped` 统计错过的计划写入次数，`duration_ms` 用单调时钟计算。

以下节选网络与进程两域说明编码：网络两次读取同一个采样点，不算丢弃；进程域第二次成功刷新时目标已退出。

```jsonl
{"kind":"header","schema":1,"app":"taskmgr 0.1.0","started_at":1790000000000,"interval_ms":1000,"os":"linux","arch":"x86_64","domains":["networks","process"],"target":{"pid":1234,"start_time":1789999900000,"name":"game","exe":"/opt/game"}}
{"kind":"sample","seq":1,"t":1790000001000,"networks":{"state":"ready","source_t":1790000000900,"items":[{"id":"eth0","rx_bps":1000000,"tx_bps":200000}]},"process_meta":{"state":"ready","source_t":1790000000950},"process":{"pid":1234,"start_time":1789999900000,"name":"game","exe":"/opt/game","cpu":25.0,"memory":2147483648,"virtual_memory":8589934592,"read_bps":4096,"write_bps":8192}}
{"kind":"sample","seq":2,"t":1790000002000,"networks":{"state":"ready","source_t":1790000000900,"items":[{"id":"eth0","rx_bps":1000000,"tx_bps":200000}]},"process_meta":{"state":"ready","source_t":1790000001950},"process":null}
{"kind":"footer","ended_at":1790000002100,"samples":2,"duration_ms":2100,"dropped":0}
```


- 单位固定：字节、字节/秒、百分比 0–100。
- 时间戳为 epoch 毫秒（UTC）。
- `schema` 用于后续演进；新增字段保持向后兼容。
- 默认文件位置：
  - Linux：`$XDG_DATA_HOME/taskmgr/recordings/`，
    默认 `~/.local/share/taskmgr/recordings/`。
  - Windows：`%LOCALAPPDATA%\taskmgr\recordings\`。
- 文件名：`taskmgr-YYYYMMDD-HHMMSS.jsonl`，使用 `create_new` 防止覆盖。
- 每条记录 flush；崩溃时最多丢失当前行。
- 正常停止时写 footer，包含样本数、时长、丢弃数。

#### 启停与生命周期

- CLI：`taskmgr record`，无 TUI，前台运行；Ctrl+C 触发优雅停止。
  可选 `--duration` 作为保险，默认手动停止。
- TUI：快捷键或设置页动作启停；状态栏显示
  `● REC 00:01:23 · 84 条`。TUI 退出流程见 §5.8。
- 写盘失败（磁盘满、无权限）时停止录制、记录日志、
  状态栏提示；不崩溃、不影响采样。
- Headless 录制只启动性能相关采样组（system / disks / networks / gpus，
  以及启用进程录制时的 processes），不启动服务、启动项、会话采样。

#### 配置与 CLI

```toml
[record]
interval = "1s"
output_dir = ""      # 空表示平台默认目录
```

```text
taskmgr record [--interval 1s] [--output <path>] [--duration 30m]
               [--process <pid> | --process-name <name>]
```

### 5.5 `app/`

- `run.rs`：主循环，驱动事件、分发、绘制。
- `state.rs`：全局状态，包括当前页签、弹窗栈、输入焦点、退出标志、
  状态栏消息、录制状态、只读标志。
- `tabs.rs`：页签枚举、标题 i18n key、快捷键、注册顺序。
- `keymap.rs`：默认键位、配置覆盖、冲突检测，
  把输入事件映射为全局 `Action` 或页签 `PageAction`。
- `dispatch.rs`：动作路由、只读拦截、确认流程、命令入队。

输入焦点：

```rust
pub enum Focus {
    Normal,
    TextInput { target: InputTarget },
    Popup,
}
```

路由顺序：

1. 文本输入焦点：可打印字符、Backspace、方向键、Home/End 全部吸收。
2. 弹窗栈最上层。
3. 当前页签的 `PageAction`。
4. 全局 `Action`。

`Ctrl+C` 是保留的紧急退出，任何焦点下都生效。

确认流程：

- 页签只返回 `PageIntent`，不持有命令发送端。`dispatch` 从意图固定目标，按策略产生 `PendingAction`（结束进程、结束进程树、停止服务、
  切换启动项等），压入 `app` 的确认弹窗栈。
- 确认后只用弹窗持有的目标生成 `Command`，不重新读取选中行；取消不产生命令。禁用确认不跳过只读与身份检查。
- 只读模式下，写动作在 `dispatch` 处直接拒绝并提示。

录制控制：

- `app` 持有一个 `record` 控制器句柄。
- 全局快捷键启停系统级录制；进程页提供“录制选中进程”动作。
- 录制状态（是否录制、开始时间、样本数、文件路径、错误）
  存放在应用状态中，状态栏读取。

### 5.6 `ui/`

- `mod.rs`：顶层绘制流程，顺序为“布局 → 当前页签 → 弹窗栈”。
- `layout.rs`：页签栏、内容区、状态栏的区域划分。
- `theme.rs`：把配置中的原始颜色值解析为运行时 `Style`；
  非法颜色回退默认值并记录 warning。
- `widgets/`：跨页签复用的无业务组件：
  - `data_table`：通用表格。
  - `sparkline`：历史曲线。
  - `gauge`：百分比仪表。
  - `tab_bar`：页签栏。
  - `popup`：无按钮的容器/定位组件。
  - `dialog`：带按钮与焦点的确认框。
  - `input`：文本输入框。
  - `status_bar`：状态栏。
  - `legend`：图表图例。
- `pages/`：每个页签一个目录，统一结构：
  - `mod.rs`：页签身份、入口。
  - `state.rs`：本页签局部状态。
  - `view.rs`：渲染。
  - 其余按需：`sort.rs`、`filter.rs`、`tree.rs`、`ops.rs`、`detail.rs` 等。
- `pages/page.rs`：统一的页面契约与 `PageAction`。

页面契约：

```rust
pub enum PageAction {
    MoveUp, MoveDown, PageUp, PageDown,
    SortBy(SortKey), ToggleFilter, ToggleCollapse,
    Confirm, Cancel, ...
}

pub trait Page {
    fn on_enter(&mut self, ctx: &mut PageCtx<'_>);
    fn on_snapshot(&mut self, ctx: &mut PageCtx<'_>);
    fn handle(&mut self, action: PageAction, ctx: &mut PageCtx<'_>) -> Vec<PageIntent>;
    fn draw(&mut self, frame: &mut Frame, area: Rect, ctx: &PageCtx<'_>);
    fn bindings(&self) -> &[(KeyEvent, PageAction)];
}
```

- `PageCtx` 提供 `&Store`、`&I18n` 等只读上下文。
- 页签数量固定，`ui/pages/mod.rs` 使用枚举分发，不使用 `dyn Page`。
- 页签缓存排序/过滤结果，以域数据的 `Arc` 指针、
  排序键、过滤词为失效条件。

进程树：

- 由进程页从扁平进程快照派生，放在 `pages/processes/tree.rs`。
- 根节点：父进程不存在、父 PID 指向自己，或检测到环时截断。
- 折叠状态以 `ProcessKey` 为键，刷新和 PID 复用时保持稳定。
- 过滤命中时保留祖先链；是否保留后代作为页签选项。
- 排序在同层级内生效；渲染前把可见节点压平为行，
  选中与滚动基于压平后的行。
- 结束进程树的意图从同一份完整快照固定根及后代的去重 `ProcessKey`，不受过滤或折叠影响。弹窗展示目标与数量；之后出现的新后代不在操作范围内。

性能页：

- `pages/performance/` 包含 `cpu.rs`、`memory.rs`、`disk.rs`、
  `network.rs`、`gpu.rs`。
- GPU 按 PCI 地址区分多卡；不可得字段显示 `N/A`；
  历史曲线遇到缺失点留空。
- 进程 CPU 列显示整机归一后的 0–100。

### 5.7 `events/`

- `stream.rs`：事件流，合并终端输入、定时 tick、命令结果、
  数据源停止通知等。**不合并快照**，快照直接从 store 读取。
- `input.rs`：crossterm 输入事件到内部输入事件的转换。
- `tick.rs`：重绘节拍，默认 100ms；只用于唤醒与清理过期消息。
- `channel.rs`：命令结果、录制状态、数据源停止通知等通道。

主循环不接收“快照通道”：每次循环直接读取 store 的最新值。
这样 UI 变慢时不会积压旧快照，也不会引入快照队列。

### 5.8 `terminal/`

- `init.rs`：raw mode、备用屏幕、鼠标捕获（可选）。
- `restore.rs`：RAII 守卫，离开作用域即恢复终端。
- `panic_hook.rs`：进程级 hook 区分可隔离的工作线程故障与致命故障。采样线程入口捕获可展开的 panic，将负责的域标为 `Stopped` 并通知 UI；hook 不操作终端、不向 stderr 输出。`panic=abort` 不提供线程级隔离。

终端由 UI 线程管理。正常退出、Ctrl+C 与致命错误使用同一关闭顺序：

1. 停止接收写操作，取消待确认和已排队未开始的操作；在途操作按截止时间收尾，结果上报不得依赖 UI 继续消费通道。
2. 停止录制，正常写 footer 并 flush；写盘失败保留已写内容并继续清理。
3. 停止采样，限时回收采样线程和执行器。外部操作必须可取消或有超时，不以无限期 `join` 实现限时等待。
4. 通过幂等 RAII 守卫恢复终端。清理出错或超时优先恢复终端，致命错误在恢复后才输出。

### 5.9 `i18n/`

- `mod.rs`：初始化 `rust-i18n`、封装语言切换。
- `lang.rs`：语言检测与标签解析。

使用 `rust-i18n 4.2`，编译期嵌入 TOML，运行时切换：

```rust
rust_i18n::i18n!("locales", fallback = "en-US");
```

- 资源文件：`locales/en-US.toml`、`locales/zh-CN.toml`。
- 语言优先级：
  1. 命令行 `--lang <tag>`
  2. 配置 `[ui].language`（`auto` / `en-US` / `zh-CN`）
  3. 环境变量 `LC_ALL` > `LC_MESSAGES` > `LANG`
  4. 默认 `en-US`
- 运行时切换：`rust_i18n::set_locale("zh-CN")`。
  locale 是进程级全局状态；本项目只有单 UI 线程，安全。
- 占位符使用 `%{name}` 形式：

  ```rust
  t!("status.process_killed", name = name, pid = pid)
  ```

- 缺失 key 自动回退到 `en-US`，并支持 `zh-CN → zh` 的地区回退；
  开发期可启用 `log-miss-tr` feature。
- 翻译在绘制时调用 `t!`，不缓存译文字符串。
- 数值、单位、时间格式不随语言变化；
  `KiB/MiB/GiB` 与小数点保持固定，只有文案走 i18n。
- 中文宽字符宽度交给 ratatui 的 Unicode width 处理。

### 5.10 `common/`

- `units.rs`：字节、百分比、速率的单位换算。
- `format.rs`：表格列、时间、容量的展示格式。
- `time.rs`：采样间隔、时间差与单调时钟辅助。
- `error.rs`：统一错误展示与用户可读文案。

### 5.11 日志与诊断

使用现成库：

- `tracing`
- `tracing-subscriber`（`EnvFilter`）
- `tracing-appender`（按天滚动、非阻塞）

位置：

- Linux：`$XDG_STATE_HOME/taskmgr/logs/`，
  默认 `~/.local/state/taskmgr/logs/`。
- Windows：`%LOCALAPPDATA%\taskmgr\logs\`。
- 文件名：`taskmgr.YYYY-MM-DD.log`，默认保留 7 天。

级别优先级：`--log-level` > `RUST_LOG` > 配置 `[logging].level`，
默认 `info`。

行为：

- 启动时先初始化日志，再进入 raw mode；
  日志初始化失败不阻止启动，启动后在状态栏提示。
- TUI 运行期间禁止写 stdout/stderr；运行期信息只走日志或状态栏。
- 记录内容：
  - 启动：版本、配置路径、生效配置（脱敏）、语言、只读模式。
  - 采集：数据源不可用、权限不足、慢采样（超过 2× 间隔）、
    线程退出。
  - 操作：结束进程、服务启停、启动项开关的结果与耗时。
  - 配置重载与解析错误。
  - 致命 panic：恢复终端后把 backtrace 写入日志，再输出到 stderr。
- 不记录：每帧渲染、每次快照、进程命令行原文
  （可能含敏感信息，除非 debug 级显式开启）。
- 采样线程顶层包一层 guard；panic 时通过事件通道上报
  `SourceDown`，状态栏显示“某数据源已停止”，
  避免界面静默停在旧数据。

## 6. 数据流

```text
sources ──> 采样线程 ──> Store（最新快照） ──> UI 绘制
                    │
                    ├──> History（环形缓冲） ──> 图表
                    │
                    └──> Recorder（可选） ──> recordings/*.jsonl

UI ── PageIntent ──> dispatch ── Command 队列 ──> 命令执行线程 ──> sources（写操作） ──> CommandDone
```

主循环（`app/run.rs`）每轮：

1. 从事件流取输入、tick、命令结果、数据源通知。
2. 按输入焦点路由动作；执行全局动作、弹窗、页签局部动作。
3. 从 `Store::view()` 获取各域 `Arc` 句柄，通知当前页签。
4. 如果输入、命令结果、录制状态或域数据发生变化，重绘当前页签与弹窗栈。
5. 命令入队，由独立执行线程处理；结果在下轮作为事件到达。

约束：

- 渲染不得阻塞在采集上；采集慢时界面保持可响应。
- 快照只保留最新值，不排队；旧快照没有消费价值。
- 采集失败不终止程序，保留上一次有效数据并标记过期。
- CPU、进程 CPU、GPU 使用率首次采样不可用，展示占位符。
- 历史点由生产者直接写入，不依赖 UI 刷新频率。

## 7. 多页签架构

### 页签抽象

每个页签实现 `ui/pages/page.rs` 中的 `Page` 契约：

- 进入：接收 `PageCtx`，可初始化局部状态。
- 快照更新：接收新的 store 视图，按需重建派生数据。
- 动作：处理 `PageAction`，只返回由应用层处理的操作意图。
- 绘制：给定区域与帧对象。
- 键位：声明本页签内的局部快捷键。

页签实现细节留在各自目录，`ui/pages/mod.rs` 只负责枚举注册与转发。
`app/tabs.rs` 只保存页签元数据（标题 key、顺序、全局快捷键），
避免两处注册表分叉。

### 状态划分

| 状态 | 归属 | 生命周期 |
|---|---|---|
| 当前页签、弹窗栈、输入焦点、退出标志 | `app/state.rs` | 整个进程 |
| 录制状态、只读标志、状态栏消息 | `app/state.rs` | 整个进程 |
| 选中行、排序键、过滤词、折叠状态、滚动位置 | 各页签 `state.rs` | 页签实例 |
| 最新快照 | `collect/store.rs` | 整个进程 |
| 历史曲线 | `collect/history.rs` | 整个进程 |
| 配置、主题 | `config/` | 启动时加载，命令触发重载 |

### 新增页签的固定步骤

以“服务”页签为例：

1. `core/service.rs`：新增或复用数据模型。
2. `sources/traits.rs`：新增 `ServiceSource`。
3. `sources/linux/service.rs`、`sources/windows/service.rs`：各自实现。
4. `collect/snapshot.rs` 与 `store.rs`：快照中加入对应域。
5. `collect/sampler.rs`：加入对应采样组与默认间隔。
6. `ui/pages/services/`：新增 `mod.rs`、`state.rs`、`view.rs`、`ops.rs`。
7. `ui/pages/mod.rs` 与 `app/tabs.rs`：注册页签、标题 key 与快捷键。
8. `locales/*.toml`：补充页签与列标题文案。

若新增页签需要改动 `main.rs`、`app/run.rs` 或 `ui/mod.rs` 的主体逻辑，
说明页签抽象被破坏，应先修抽象再继续。

## 8. 事件与刷新模型

- **输入事件**：来自 crossterm 的键盘与（可选的）鼠标事件。
- **定时事件**：固定 tick（默认 100ms），用于唤醒主循环、
  清理过期状态栏消息、检查录制状态。
- **命令结果**：写操作执行完成后回送 `CommandDone`。
- **数据源通知**：采样线程 panic 或数据源停止时回送 `SourceDown`。
- **快照**：不通过事件传递；主循环直接读取 store 最新值。

设计约束：

- tick 只负责唤醒与重绘判断，不触发采集。
- 重绘采用脏标记：输入、命令结果、录制状态变化，
  或页面使用的域数据、采样状态、可见过期时长发生变化时才重绘。
- 有界通道只用于命令与通知；命令不允许丢弃。
- 快照采用 latest-value，不积压。
- 采样线程的 panic 必须被主线程感知，避免界面停在旧数据上。

## 9. 配置

配置优先级：内置默认值 < 配置文件 < 命令行参数。

配置文件位置：

- Linux：`~/.config/taskmgr/config.toml`
- Windows：`%APPDATA%\taskmgr\config.toml`

`config/default.toml` 通过 `include_str!` 编译期嵌入，作为内置默认值。

配置示例：

```toml
[ui]
language = "auto"          # auto | en-US | zh-CN
theme = "default"
show_icons = true
mouse = false

[intervals]
# 支持 "500ms" / "2s" / "1m"；非法值回退默认并记录 warning
system    = "1s"           # CPU + 内存
processes = "1s"
disks     = "2s"
networks  = "1s"
gpus      = "1s"
services  = "10s"
startup   = "60s"
sessions  = "30s"

[history]
points = 300

[record]
interval = "1s"
output_dir = ""            # 空表示平台默认目录

[logging]
level = "info"
dir = ""                   # 空表示平台默认目录
retain_days = 7

[safety]
confirm_dangerous = true
readonly = false

[keybindings]
quit = "q"
# 其余键位按同样格式覆盖；冲突时记录 warning 并保留默认值
```

约定：

- 配置解析失败时，记录警告并用默认值继续启动，不阻止程序运行。
- 单个配置项非法时，只回退该项，其余配置继续生效。
- `ReloadConfig` 是应用动作。`config` 读取并校验，`app` 按原优先级应用配置；重载失败保留上一份生效配置。非法安全设置不能解除只读，命令行只读不可被重载覆盖。
- `app` 应用主题、语言、日志级别、键位及安全策略，通过独立采样控制通道发送间隔；立即刷新和停止也不经过写命令队列。
- `dispatch` 与执行器共享安全策略。切换只读与批准开始写操作使用同一同步边界：取消待确认写操作，拒绝已排队但未开始的目标；已开始的系统调用不承诺撤销，批量操作逐目标检查。

- 语言选择同时受命令行、配置、环境变量影响，优先级见 `i18n`。
- 只读模式与危险操作确认归安全相关配置，见第 17 节。

## 10. 错误处理

- 入口使用 `color-eyre` 统一收集上下文。
- 数据源错误分类为 `Unavailable`、`Denied`、`Unsupported`、`Io`，
  每种都有对应的用户提示，而不是统一显示内部错误。
- 采集错误不终止程序：保留上一次有效数据，标记过期，
  写入日志并在状态栏提示。
- 写操作结果通过 `CommandDone` 回主循环，
  成功与失败都在状态栏可见。
- TUI 运行期不写 stdout/stderr；错误走状态栏与日志文件。
- 可隔离的线程 panic 与致命错误分别按 §5.8 处理。
- 采样线程 panic 通过 guard 上报 `SourceDown`；
  录制写盘失败停止录制并报告，不拖垮主程序。

## 11. 国际化

实现方式见 5.9。补充约定：

- key 使用 ASCII 与点分层级，按页面/区域划分命名空间，
  例如 `tab.processes`、`processes.column.pid`、`status.process_killed`。
- 占位符统一 `%{name}` 形式，由 rust-i18n 完成替换。
- 缺 key 时先回退 `en-US`，再回退显示 key 本身；
  每个缺失 key 只记录一次 warning。
- 翻译在绘制时进行，不缓存译文字符串，保证切换语言后立即生效。
- 中文宽字符由 ratatui 处理；列宽按显示宽度计算。
- 测试：单独解析两份 TOML 比对 key 集合；
  关键页面用 `TestBackend` 在两种 locale 下各渲染一次。

## 12. 日志与诊断

实现方式见 5.11。补充约定：

- 日志与状态栏的分工：
  - 状态栏：用户需要立刻知道的结果与短提示。
  - 日志：排查问题所需的上下文、耗时、错误分类。
- 同一错误重复出现时做节流，避免写爆日志。
- 慢采样定义为单次刷新超过该域间隔的 2 倍，
  记录域名称、耗时与当时的进程/接口数量。
- 录制开始、停止、路径、样本数、错误写入日志。

## 13. 目录结构

```text
taskmgr/
├── Cargo.toml
├── README.md
├── config.example.toml
├── docs/
│   ├── ARCHITECTURE.md
│   └── README.md
├── src/
│   ├── main.rs
│   ├── cli.rs
│   ├── app/        { mod, run, state, tabs, keymap, dispatch }
│   ├── config/     { mod, file, theme, default.toml }
│   ├── core/       { mod, action, process, system, disk, network, gpu,
│   │                 service, startup, user, metrics }
│   ├── i18n/       { mod, lang }
│   ├── locales/    { en-US.toml, zh-CN.toml }
│   ├── sources/
│   │   ├── { mod, traits, factory, error }
│   │   ├── sysinfo/ { mod, system, process, disk, network, gpu }
│   │   ├── linux/   { mod, service, startup, session }
│   │   └── windows/ { mod, service, startup, session }
│   ├── collect/    { mod, sampler, snapshot, diff, history, store,
│   │                 command, process_ops }
│   ├── record/     { mod, recorder, format, headless }
│   ├── ui/
│   │   ├── { mod, theme, layout }
│   │   ├── widgets/ { data_table, sparkline, gauge, tab_bar, dialog,
│   │   │             popup, input, status_bar, legend }
│   │   └── pages/
│   │       ├── { mod, page }
│   │       ├── processes/   { mod, state, view, sort, filter, tree, detail }
│   │       ├── performance/ { mod, state, view, cpu, memory, disk,
│   │       │                 network, gpu }
│   │       ├── services/    { mod, state, view, ops }
│   │       ├── startup/     { mod, state, view, ops }
│   │       ├── users/       { mod, state, view }
│   │       └── settings/    { mod, state, view }
│   ├── events/     { mod, stream, input, tick, channel }
│   ├── terminal/   { mod, init, restore, panic_hook }
│   └── common/     { mod, units, format, time, error }
├── tests/
└── benches/
```

## 14. 扩展指南

### 新增数据源

1. 在 `core/` 定义模型。
2. 在 `sources/traits.rs` 新增 trait；如需平台原生实现，
   在 `sources/linux/`、`sources/windows/` 各实现一份。
3. 在 `sources/factory.rs` 注册构造入口。
4. 在 `collect/snapshot.rs`、`store.rs` 聚合快照。
5. 在 `collect/sampler.rs` 增加采样组与默认间隔。
6. 在 `config/default.toml` 增加间隔默认值。
7. 由页面、录制器或历史消费。

### 新增页签

1. 复用或新增 `core/` 模型。
2. 如需新数据，按“新增数据源”接入。
3. 在 `ui/pages/<name>/` 新建 `mod.rs`、`state.rs`、`view.rs`；
   有写操作时增加 `ops.rs`。
4. 实现 `Page` 契约，声明 `PageAction` 与键位。
5. 在 `ui/pages/mod.rs`、`app/tabs.rs` 注册。
6. 在 `locales/` 补标题与列名。

### 新增平台（例如 macOS）

1. sysinfo 覆盖的数据域无需改动。
2. 在 `sources/` 下新增 `macos/`，实现服务、启动项、登录会话等原生部分。
3. 在 `sources/factory.rs` 增加 `cfg(target_os = "macos")` 分支。
4. 在 `Cargo.toml` 增加 `[target.'cfg(target_os = "macos")'.dependencies]`。
5. 其它层无需改动；若某个 trait 无可用数据，返回 `Unsupported`。

### 新增语言

1. 在 `locales/` 新增 `<tag>.toml`。
2. 在 `i18n/lang.rs` 增加标签解析。
3. 在配置与命令行文档中补充可选值。
4. 更新 key 集合一致性测试。

### 扩展录制字段

1. 在 `record/format.rs` 增加字段，保持旧字段不变。
2. 如语义不兼容，提升 `schema` 版本并记录迁移说明。
3. 更新录制测试与文档示例。

### 插件边界

本版本不支持运行时插件。保留的扩展点是
`sources` 的 trait、`Page` trait、`Command` 通道与 `record` 的格式层。
不要在 `core`/`ui` 中泄漏 sysinfo 或平台具体类型；
未来若做插件，再在这些边界上增加注册机制。

## 15. 测试策略

- **单元测试**：
  - `core/` 的排序、过滤、进程树构建。
  - `collect/diff.rs` 的速率与 CPU 归一化。
  - `collect/history.rs` 的环形缓冲与时间戳。
  - `config/` 的合并、默认值、非法值回退。
  - `record/format.rs` 的 JSONL 序列化与反序列化。
  - `i18n/` 的 key 集合一致性。
- **集成测试**：
  - 用假的 `Source` 实现替换数据源，验证采样、store 发布、
    历史追加、命令执行与页面路由。
  - 使用显式时间戳或可注入时钟，避免依赖真实系统状态。
  - 录制器写入临时文件后解析，断言 header / sample / footer。
- **验收场景**：确认期间 PID 复用不误杀；树操作包含原快照中的折叠后代，不包含确认期间出现的新后代；采样失败保留旧值、不重复追加历史，恢复后清除提示；采样线程 panic 不破坏终端；只读切换拒绝未开始的目标；结果通道满时退出仍恢复终端。逐行解析 §5.4 示例，验证两个网络样本共享 `source_t`、第二个进程值为空且 `dropped` 为零。
- **渲染测试**：
  - 使用 ratatui 的 `TestBackend`，对固定输入断言输出缓冲。
  - 中英文两种 locale 各渲染一次关键页面。
- **样本数据**：
  - `tests/fixtures/` 保存 systemctl 输出、XDG autostart 文件、
    utmp 样本等，供原生解析函数离线测试。
  - sysinfo 覆盖的解析无需 fixtures。
- **基准测试**：
  - 万级进程的排序与过滤。
  - 一帧渲染耗时。
  - 历史追加与图表取点。

## 16. 性能考虑

- 每个采样组一个独立线程；互不阻塞。
- CPU 与进程使用两个独立 `System` 实例，避免进程刷新拖慢 CPU 曲线。
- Store 使用 latest-value，不排队；UI 帧开始时克隆 `Arc` 句柄，
  绘制期间不持锁。
- 每个域每次刷新只分配一个 `Arc` 控制块；
  未变化的域零分配；不重建外层 `Snapshot`。
- 页签缓存排序/过滤结果，以 `Arc::ptr_eq` + 排序键 + 过滤词失效。
- 历史使用固定容量环形缓冲，内存有界。
- sysinfo 进程刷新使用 `ProcessRefreshKind` 控制字段；
  不需要 tasks 时关闭；录制目标进程时优先定向刷新。
- 高频数据的格式化放到渲染时进行，不在采集时预生成字符串。
- tick 默认 100ms，只在脏状态下重绘。
- 录制写盘按行 flush，1 Hz 下开销很小；录制不参与采样。

## 17. 安全与权限

- 结束进程、停止服务、切换启动项默认需要确认；
  确认流程见 5.5。
- 支持只读模式：`dispatch` 禁止一切写动作，
  命令执行层再做一次校验；热重载后立即生效。
- 权限不足时给出明确提示（`Denied`），不静默失败。
- 不执行 shell 拼接命令：
  - Linux 服务使用 `systemctl` 参数数组；
  - 其它系统调用直接使用 sysinfo 或 `windows-rs`。
- 判断操作成功时不能只看“信号已发送”，
  要等待目标状态变化或超时后报告。
- 录制文件可能包含进程名、exe 路径、PID：
  - 默认不记录命令行；
  - 录制文件只保存在本地；
  - 启动录制时在日志中记录路径，便于用户管理。
- 日志不记录进程命令行原文、密钥或环境变量。

## 18. 里程碑

1. 终端生命周期 + 单页签进程列表：
   sysinfo 适配、结束进程、确认与只读模式。
2. 分域采样 + Store/History + 性能页：
   CPU、内存、磁盘、网络、GPU。
3. 页签框架 + 进程树：
   排序/过滤缓存、折叠、详情、结束进程树。
4. 服务、启动项、登录会话：
   原生 sources、写操作与权限错误分类。
5. 配置、主题、键位、i18n、日志：
   热重载、语言切换、日志文件与采样线程健康。
6. 录制：
   headless `taskmgr record`、TUI 启停、JSONL、进程级录制。
7. 测试、文档、Windows 交叉检查与性能调优。

每个里程碑至少运行一次 Windows 目标检查；
平台原生模块完成后补充 Windows 实机验证。

## 附录 A. 文档变更

| 版本 | 日期 | 说明 |
|---|---|---|
| v1.0.0 | 2026-12-07 | 基于设计讨论形成基线：sysinfo 数据源、分域采样、latest-value store、进程树、后台录制、GPU、i18n、日志与安全约定 |
