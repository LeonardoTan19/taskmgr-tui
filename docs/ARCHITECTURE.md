# taskmgr-tui 架构设计

> 文档版本：v1.8.0
> 最后更新：2026-12-20
> 状态：设计基线
> 约定：实现与本文档冲突时，先更新文档，再修改代码。

## 1. 概述

taskmgr-tui 是一个运行在终端里的跨平台任务管理器，支持 Windows 与 Linux。
界面基于 ratatui，输入与终端控制基于 crossterm，采用多页签布局，
提供进程查看与管理、系统性能监控、服务管理、启动项和登录用户查看，
并支持独立的性能录制模式，用于游戏或测评期间记录系统占用。

系统指标主要由 sysinfo 采集。服务、启动项、登录会话和需要可靠进程身份的操作
由 `sources/` 下的平台适配器提供。终端控制由 `terminal/` 管理。

本文档描述项目的分层结构、模块职责、数据流、扩展方式与关键设计取舍。
分层、依赖方向、数据语义与验收场景是设计约束。目录和 Rust 片段用于说明职责，
具体文件可随功能落地，示例省略了部分类型与字段。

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

### 非目标（截至应用版本 0.1.8，后续计划见 §18）

- 不做 GUI / Web / 远程监控，仅本机 TUI 与本地录制。
- 不做运行时插件加载（动态库 / WASM）；扩展通过编译期模块与 trait 完成。
- 不将回放数据注入实时 Store，历史 PID 不参与实时操作。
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
   应用层通过 `PageCtx` 传入固定的快照与历史视图，页签不持有 Store。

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

   每次成功采样发布新的数据 `Arc`，未刷新或失败时保留原数据句柄。
   已发布的域数据不再原地修改。页签缓存以 `Arc::ptr_eq` 判断失效，
   不使用全局递增 revision。

8. **不使用 async**

   并发模型固定且规模很小：每个采样组一个线程、一个命令执行线程、
   可选的录制线程、一个 UI 线程。线程 + 通道足够，不引入运行时。

## 4. 分层与依赖

| 层 | 目录 | 职责 | 允许依赖 |
|---|---|---|---|
| 入口层 | `main.rs`, `lib.rs`, `cli.rs` | 参数解析、初始化、选择 TUI / 录制模式 | 所有层 |
| 应用层 | `app/` | 全局状态、页签注册、主循环、动作分发、键位映射、录制控制 | `core`, `config`, `collect`, `commands`, `record`, `ui`, `i18n`, `events`, `common` |
| 配置层 | `config/` | 配置定位、加载、默认值、主题原始值 | `common` |
| 领域层 | `core/` | 领域类型、进程树算法、全局动作枚举，无 IO | `common` |
| 数据源层 | `sources/` | sysinfo 适配、平台原生数据源、写操作 | `core`, `common` |
| 调度层 | `collect/` | 分域采样、差分、历史、共享快照 | `core`, `sources`, `common` |
| 命令层 | `commands/` | 写命令、执行队列、安全策略、结果 | `core`, `sources`, `common` |
| 回放层 | `replay/` | 离线回放、区间分析与导出 | `i18n` |
| 记录层 | `record/` | 会话录制、JSONL 格式、headless 入口 | `core`, `collect`, `config`, `common` |
| 渲染层 | `ui/` | 布局、组件、页签绘制、页面契约 | `core`, `config`, `collect`, `i18n`, `common` |
| 事件层 | `events/` | 输入、定时、命令结果与通知的合并 | `crossterm`, `core`, `collect`, `commands`, `common` |
| 终端层 | `terminal/` | raw mode、备用屏幕、恢复、panic hook | `crossterm` |
| 国际化层 | `i18n/` | 语言选择、rust-i18n 初始化、运行时切换 | 无 |
| 通用层 | `common/` | 格式化、单位、时间、错误 | 无 |

主要依赖如下，箭头指向被依赖的模块。完整依赖范围以表格为准，禁止循环依赖。

```text
main ──> app ──> ui ──────────> collect ──> sources ──> core ──> common
 │        ├──> record ────────> collect
 │        ├──> commands ──────> sources
 │        ├──> events ────────> commands, collect, crossterm
 │        └──> config, i18n
 ├──> terminal ──> crossterm
 └──> record（headless 模式）
```

关键约束：

- `sources` 是唯一允许出现系统平台条件编译的层。
- `events` 不依赖 `app`；它只产出输入、tick、命令结果等事件，
  按键到动作的转换由 `app/keymap.rs` 完成，避免 `app ↔ events` 环。
- `ui` 不依赖 `app`、`sources`、`record`、`commands`。只使用 `collect` 提供的只读视图类型。
- `collect` 与 `commands` 分别管理采样和写操作，互不依赖。
  `app` 收到命令结果后向受影响的采样组请求刷新。
- `record` 不依赖 `ui`；TUI 的录制启停由 `app` 控制，
  录制状态存放在应用状态中供状态栏读取。
- 主循环由 `app/run.rs` 持有，`main.rs` 只调用 `taskmgr_tui::run()`。`lib.rs` 负责初始化与模式选择，并导出基准使用的数据和视图接口。

## 5. 模块职责

### 5.1 `core/`

统一的领域模型与纯计算逻辑，不包含 IO。

| 文件 | 内容 |
|---|---|
| `action.rs` | 全局动作枚举 `Action` |
| `process.rs` | 进程条目、进程状态、展示键 `ProcessKey` 与操作目标 `ProcessTarget` |
| `process_tree.rs` | 父子关系、环检测、完整后代查询 |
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
- `ProcessKey { pid, start_time }` 用于列表选中、折叠和跨帧匹配。
  sysinfo 的启动时间精度为秒，同一秒内复用 PID 时这个键可能重复。
  进程行只保存一份展示键和原生实例标识，单独记录操作资格，按需构造操作目标。
  同一用户的多行共享不可变用户名。进程录制所需的路径、虚拟内存和 I/O 速率按需采集，
  按名称绑定时仍匹配可执行文件名。
  写操作使用 `ProcessTarget`，包含展示键和采样时取得的原生实例标识。
  标识在 `core` 中用不透明值表示，仅由 `sources` 构造和核验，原生句柄留在平台层。
  缺少可靠标识时仍可展示进程，但禁用相关写操作并说明原因。
- 容量、速率统一为字节数与每秒字节数。
- 实时与录制百分比使用 `f32`，范围 0–100：
  - 系统 CPU、GPU 使用率天然是 0–100。
  - 进程 CPU 采用**整机归一**：sysinfo 的值可能超过 100，
    展示前除以逻辑核数，使其落在 0–100。
- 时间：
  - 展示与录制的绝对时间使用 `SystemTime`；
  - 计算刷新间隔、速率、过期时长及历史点的相对位置使用单调时钟 `Instant`。
- 全局 `Action` 放在 `core/action.rs`，使 `app`、`ui`、`events`
  都能依赖它而不形成环。

### 5.2 `sources/`

数据源层，负责“从哪里读取系统数据”和“如何执行写操作”。

目录结构：

```text
sources/
├── { mod, traits, factory, error }
├── sysinfo/  { mod, system, process, disk, network, gpu }
├── linux/    { mod, process, service, startup, session }
└── windows/  { mod, process, service, startup, session }
```

按数据域拆分的 trait：

- `ProcessSource`：采集进程列表，关联同一进程实例的原生标识。
- `ProcessControl`：验证目标、结束进程并等待结果，见 §5.12。
- `SystemSource`：CPU、内存。
- `DiskSource`、`NetworkSource`：存储与网络。
- `GpuSource`：GPU 使用率与显存。
- `ServiceSource`：服务列举与启停。
- `StartupSource`：启动项列举与开关。
- `SessionSource`：登录会话。

约定：

- trait 方法返回 `Result<_, SourceError>`；错误分类为
  `Unavailable`、`Denied`、`Unsupported`、`Io` 等，供 UI 给出不同提示。
- 不支持整个域时返回 `Unsupported`，权限不足返回 `Denied`。只有成功枚举且确实无条目时
  才返回空列表。个别指标不可用时返回 `None`。无法确认枚举成功时报告不可用，
  避免把暂时读不到的进程判定为退出。
- 采样线程与命令执行线程各自在本线程调用 `factory` 构造所需的 source。
  GPU 也遵循此约定，`Gpus` 留在采样线程内，只发布纯数据 `GpuInfo`。
  线程的创建、调度和停止归调用方，factory 只负责构造。

sysinfo 覆盖情况：

| 数据 | sysinfo | 补充实现 |
|---|---|---|
| CPU / 内存 | 是 | — |
| 进程列表、父子关系、CPU、内存 | 是 | — |
| 进程命令行、可执行文件、cwd | 是（受权限限制） | — |
| 进程身份核验与结束 | 仅凭 sysinfo 的 PID 和秒级启动时间不足以确认身份 | Linux / Windows 原生进程适配器 |
| 磁盘容量与 IO | 是 | Linux 按挂载点设备号匹配 `/proc/diskstats`，区分缺失与零流量 |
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

里程碑 4 使用三个独立采样线程，分别发布只保留最新值的 `DomainView<Vec<Entry>>`。
服务、启动项和登录会话分别在 `pages/services/`、`pages/startup/`、`pages/users/` 定义数据源、列和可用操作。
三个页签分别实现 `Page`，各自持有列表状态。过滤、导航、表格和确认框由 `ui/widgets/` 提供，页签可独立替换其中任一部分。
`Entry.change` 保存可执行的目标与方向。会话、过渡中的服务和未知开关状态不提供写动作。
命令线程在十秒期限内核对服务状态或启动项版本，写入后查询实际状态。服务调用超时后系统仍可能继续处理请求。
Linux XDG 写操作使用用户级覆盖文件和同目录原子替换。Windows 保留 Run 和 Startup 原件，
仅切换可识别的 `StartupApproved` 开关。
- 权限不足必须归类为 `Denied`，不能静默失败，也不能用 shell 拼接命令。

### 5.3 `collect/`

把“读取系统信息”变成“可被 UI 消费的快照”。

- `sampler.rs`：分域采样线程与调度。
- `snapshot.rs`：各域最近一次发布结果的聚合视图，各域采样时间可以不同。
- `diff.rs`：速率与 CPU 归一化。
- `history.rs`：固定长度环形缓冲，保存最近 N 个点供图表使用。
- `store.rs`：跨页签共享的最新快照与历史。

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
- 当前页使用配置间隔，非活跃页各域使用各自配置间隔的两倍，包括服务、启动项和用户会话。
  每次切页和重载都根据原配置重新计算，后台性能曲线的采样点会更稀疏。
  TUI 录制期间性能与进程域按配置间隔采样，命令行录制不受页签调度影响。
- 切页请求刷新新页，手动刷新和命令完成也可触发一次采样。
  每个线程通过控制通道合并唤醒请求，连续采样至少相隔 250ms。切换频率保留数据源及差分基线。
- 首次采样时 CPU、进程 CPU、GPU 使用率不可用，
  展示占位符而不是 0。
- 如果两次采样的时间差异常（休眠、挂起、时钟调整），
  丢弃该点或按异常处理，避免图表出现尖峰。

#### Store 与快照

```rust
pub struct Store(RwLock<Snapshot>);

pub struct DomainView<T, H = ()> {
    pub history: VecDeque<(Instant, Arc<H>)>,
    pub data: Option<Arc<T>>,
    pub sampled_at: Option<SystemTime>, // 最近一次成功采样的时间
    pub sampled_instant: Option<Instant>, // 与 sampled_at 同次成功时记录
    pub interval: Duration, // 采样线程当前生效的计划间隔
    pub state: SampleState,
}

pub enum SampleState { Pending, Ready, Failed(SourceErrorKind), Stopped }
```

`Snapshot` 对每个采样域保存一个 `DomainView<T, H>`。生产者在锁外构造数据与历史点，
在同一短写锁内发布该域的数据、时间、状态并追加对应历史点。旧数据的释放移到锁外。

| 采样结果 | 状态 | 数据与两个成功时间 | 历史 |
|---|---|---|---|
| 尚未采样 | `Pending` | 均为空 | 不追加 |
| 成功，包括空列表 | `Ready` | 发布新 `Arc`，同时更新两个时间 | 追加本次采样点 |
| 平台不支持、拒绝访问或读取失败 | `Failed(kind)` | 保留上次成功值，没有则为空 | 不追加 |
| 线程异常退出 | `Stopped` | 同上 | 不追加 |

- `Store::view()` 在一次读锁内复制快照中的句柄与元数据，供录制器使用。
  `Store::update_frame(...)` 在同一次读锁内判断是否有变化并按需取得快照和历史视图。
  性能页仅取四个性能域。数据更新时只追加显示窗口内的新点，未更新的域复用上帧历史，窗口设置变化时重新读取。
  两者返回的视图都不持锁。快照与历史反映同一发布进度，各域无需同时采样。
- 失败或停止时显示具体原因。有旧数据时显示“上次更新于 N 秒前”，
  用 `sampled_instant` 计算时长。状态或可见秒数变化只触发重绘，不使排序缓存失效。
- 首次 CPU 差分缺值属于指标暂不可用，整个域仍可为 `Ready`。

#### 历史

- 生产者按序列维护环形缓冲。每个点保存单调采样时间和可选值，指标缺失时留空。
  UI 忙或切换页签不影响追加。已移除设备的序列在超出保留窗口后回收。
- `[history].points` 限制每个性能域的样本数，默认 300 点。图表按单调时间对齐，
  显示最近 `[history].window`（默认 60s），历史不足的部分留空。

- 完整快照供当前详情和 JSONL v1 录制使用。仅 TUI 的四个性能域生成历史点，
  同一批设备共用采样时间。磁盘和网络保留双向速率，GPU 保留使用率。
  设备 ID 与顺序不变时，各点共享同一份 ID 表。增删或重排后生成新表，旧表随最后一个引用释放。
- 系统历史只保留整机和各核心 CPU 使用率、内存和交换空间已用字节数。
  CPU 和 GPU 历史百分比按 0.01% 存为 `u16`，缺失值用 `u16::MAX` 表示。
  最新值和录制仍使用原始精度。历史容量与显示窗口保持独立。

#### 差分与速率

- 磁盘和网络按设备标识匹配相邻两次成功采样的累计字节数，
  速率 = 计数差 / 实际 `Instant` 间隔。首点、计数回退、设备重现、采样失败后恢复
  或间隔异常时不输出速率。单方向缺值不影响另一方向。
- 进程 CPU 使用率除以逻辑核数，统一为整机 0–100。
- 系统 CPU 直接使用 sysinfo 的 0–100 整机值。
- 差分与归一化逻辑集中在 `diff.rs`，便于单元测试。

### 5.4 `record/`

独立的性能录制层。它不是 TUI 历史曲线的持久化，而是“一次录制 = 一个会话文件”。

- `recorder.rs`：录制线程、读取 store、启停控制。
- `format.rs`：JSONL v1 的 header / sample / footer 定义与写入。
- `headless.rs`：CLI 录制入口。

基本行为：

- 写入间隔取 CLI `--interval` 或 `[record].interval`，会话开始后固定。
  录制线程按单调时钟调度，每次从 `Store::view()` 取最新值写盘。
- Headless 模式下，显式传入 `--interval` 时，`headless.rs` 同时把该值作为各启用域的
  目标采样间隔，按 §5.3 的下限分别钳制。省略该参数时沿用 `[intervals]`。
- TUI 录制期间性能与进程域使用配置间隔，停止后恢复按页调度。配置重载后重新计算计划。
  例如写入间隔为 250ms、网络采样间隔为 1s 时，通常会有四行共享一个 `source_t`。
- 写入慢于采样时，中间的点和峰值可能未被记录。错过写入时刻时跳过该次写入，
  不补写旧行。重复读取同一个点和未读取的中间采样点均不计入 `dropped`。
- 支持只录制系统指标，也支持附加一个目标进程。
- 录制器只写 JSONL。CSV 导出由独立的回放分析入口提供。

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
- CLI 在进程域首次成功刷新后选择目标，首次刷新失败或线程停止时报告启动失败。按 PID 选取当前实例。
  按名称精确匹配进程名或 exe 文件名，多个匹配时选择 `start_time` 最新者。
  目标不存在或无法可靠绑定实例时启动失败并说明原因。
- TUI 从已显示的帧固定目标。会话期间按原生实例标识匹配，目标退出后不重新绑定。
  原生标识仅在内存中使用，文件中由 header 保存目标展示信息。
- 列表采集保留基础数据。按名称查询仅首次遍历可执行文件路径。绑定后采样线程仅对
  目标实例额外刷新路径和 I/O，首次无差分基线时速率为空。录制线程结束后撤销请求。
  若目标路径尚不可用，录制线程至多等待一个写入周期（上限 500ms）再写 header，超时写 `null`。

#### JSONL v1

UTF-8，每个物理行是一个完整 JSON 对象。正常会话由 header、零条或多条 sample 和 footer 组成；异常中断可以没有 footer，此前完整的行仍可解析。

- header 的 `domains` 列出启用域，未启用的域不写。`interval_ms` 为计划写入间隔，
  `sampling_intervals_ms` 按录制域名记录会话开始时各域经钳制的生效间隔。
  录制域 `process` 使用采样组 `processes` 的间隔。TUI 重载后间隔变化时，
  采样线程同步更新 Store 中的 `interval`。首次读到变化的 sample 追加完整的
  `sampling_intervals_ms`，沿用至下一次变化。
- `t` 是读取 Store 的时间，`source_t` 是各域最近成功的采样时间。
  实际采样间隔可能因调度或采集耗时偏离设定值。绝对时间（含 `start_time`）
  采用 UTC epoch 毫秒，换算不提高底层精度。
- 域状态为 `pending`、`ready`、`failed` 或 `stopped`。`failed` 的 `error` 记录错误类别，
  包括 `unsupported`、`denied`、`unavailable`、`io`。失败或停止时保留旧数据与原时间，
  从未成功时数据和 `source_t` 为 `null`。成功的空列表写 `items: []`，单项指标不可用写 `null`。
- `process_meta` 保存进程域状态和时间。只有成功刷新且确认原实例不在时才判定退出，
  此后 `process` 为 `null`。身份暂时无法核验时按该目标读取失败处理，不能写入其他实例的数据。
- `seq` 从 1 连续编号，`samples` 统计成功写入的样本，`dropped` 统计错过的计划写入次数，
  `duration_ms` 用单调时钟计算。

以下节选网络与进程两域说明编码：网络两次读取同一个采样点，不算丢弃；进程域第二次成功刷新时目标已退出。

```jsonl
{"kind":"header","schema":1,"app":"taskmgr-tui 0.1.0","started_at":1790000000000,"interval_ms":1000,"sampling_intervals_ms":{"networks":2000,"process":1000},"os":"linux","arch":"x86_64","domains":["networks","process"],"target":{"pid":1234,"start_time":1789999900000,"name":"game","exe":"/opt/game"}}
{"kind":"sample","seq":1,"t":1790000001000,"networks":{"state":"ready","source_t":1790000000900,"items":[{"id":"eth0","rx_bps":1000000,"tx_bps":200000}]},"process_meta":{"state":"ready","source_t":1790000000950},"process":{"pid":1234,"start_time":1789999900000,"name":"game","exe":"/opt/game","cpu":25.0,"memory":2147483648,"virtual_memory":8589934592,"read_bps":4096,"write_bps":8192}}
{"kind":"sample","seq":2,"t":1790000002000,"networks":{"state":"ready","source_t":1790000000900,"items":[{"id":"eth0","rx_bps":1000000,"tx_bps":200000}]},"process_meta":{"state":"ready","source_t":1790000001950},"process":null}
{"kind":"footer","ended_at":1790000002100,"samples":2,"duration_ms":2100,"dropped":0}
```


- `system.data` 包含 `cpu`、`cores`、`memory_used`、`memory_total`、`memory_available`、`swap_used` 和 `swap_total`。
  `disks`、`networks`、`gpus` 用 `items` 数组列出设备，每项包含 `id` 和 `name`。
- 单位固定：字节、字节/秒、百分比 0–100。
- 时间戳为 epoch 毫秒（UTC）。
- `schema` 用于后续演进；新增字段保持向后兼容。
- 默认文件位置：
  - Linux：`$XDG_DATA_HOME/taskmgr-tui/recordings/`，
    默认 `~/.local/share/taskmgr-tui/recordings/`。
  - Windows：`%LOCALAPPDATA%\taskmgr-tui\recordings\`。
- 文件名：`taskmgr-tui-YYYYMMDD-HHMMSS.jsonl`，使用 `create_new` 防止覆盖。
- 每行写完后 flush，减少进程异常退出时的用户态缓冲损失。文件末尾可能有不完整行，
  不承诺系统崩溃或断电后的持久性。
- 正常停止时写 footer，包含样本数、时长、丢弃数。

#### 启停与生命周期

- CLI：`taskmgr-tui record`，无 TUI，前台运行；Ctrl+C 触发优雅停止。
  可选 `--duration` 作为保险，默认手动停止。
- TUI：默认按 `o` 启停系统录制，进程列表按 `O` 可附加选中进程，录制中任一录制键可停止；状态栏显示
  `● REC 00:01:23 · 84 条`。TUI 退出流程见 §5.8。
- 写盘失败（磁盘满、无权限）时停止录制、记录日志、
  状态栏提示；不崩溃、不影响采样。
- Headless 录制只启动性能相关采样组（system / disks / networks / gpus，
  以及启用进程录制时的 processes），不启动服务、启动项、会话采样或写命令执行器。

#### 配置与 CLI

```toml
[record]
interval = "1s"
output_dir = ""      # 空表示平台默认目录
```

```text
taskmgr-tui record [--interval 1s] [--output <path>] [--duration 30m]
               [--process <pid> | --process-name <name>]
```

#### 离线回放 `replay/`

`lib.rs` 在启动实时采样和执行器之前分派 `replay`。交互模式复用终端恢复机制，
`--summary` 与 `--csv` 直接输出并退出。文件内容不触发实时操作。

- `reader.rs` 逐行扫描 v1，每 64 个有效样本记录文件偏移、上次时间和累计时间。
  相邻 `t` 的非负差值构成相对时间轴。回拨按零间隔处理，超过两倍写入周期标记疑似断档。
  跳过损坏行。缺少有效 footer 时仍允许回放，无法据此确定丢弃数。
- `view.rs` 按单调时钟控制播放，使用独立的[回放按键](REPLAY.md#回放按键)。
- `analysis.rs` 按相对时间闭区间扫描，连续相同 `source_t` 的 ready 样本按域只计一次。
  峰值位置采用首次出现的相对写入时间。对比按相同指标与设备 ID 配对，单侧缺失显示占位符。
  CSV 按文件 A、B 顺序保留逐次写入的源时间、状态、单位与原始数值。

### 5.5 `app/`

- `run.rs`：主循环，驱动事件、分发、绘制。
- `state.rs`：全局状态，包括当前页签、弹窗栈、输入焦点、退出标志、
  状态栏消息、录制状态、共享安全策略句柄、最近成功绘制的帧视图。
- `tabs.rs`：页签注册顺序，复用 UI 的页签标识。
- `keymap.rs`：处理输入焦点和重复事件，按 `config/keys.rs` 的生效绑定分发全局 `Action` 或页签 `PageAction`。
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
  - `entry_list`：条目列表的过滤缓存、选择和默认视图。
  - `filter`、`selection`：过滤输入与行导航，供进程页和条目列表复用。
  - `sparkline`：历史曲线。
  - `gauge`：百分比仪表。
  - `tab_bar`：页签栏。
  - `popup`：无按钮的容器/定位组件。
  - `dialog`：带按钮与焦点的确认框。
  - `input`：文本输入框。
  - `status_bar`：各页均使用黄字、终端默认背景。过滤编辑时独占状态行，其他时候依次显示临时消息、采样异常或页面摘要。失败和停止时附上最近成功采样的时间差。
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
    MoveUp, MoveDown, PageUp, PageDown, Confirm, Cancel,
    Processes(ProcessAction),
    Performance(PerformanceAction),
    Services(ServicePageAction),
    // 其余页面按需增加专属动作
}

pub struct PageCtx<'a> {
    pub snapshot: &'a Snapshot,
    pub history: &'a HistoryView,
    pub i18n: &'a I18n,
    pub theme: &'a Theme,
}

pub trait Page {
    fn on_enter(&mut self, ctx: &PageCtx<'_>);
    fn on_snapshot(&mut self, ctx: &PageCtx<'_>);
    fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Vec<PageIntent>;
    fn draw(&mut self, frame: &mut Frame, area: Rect, ctx: &PageCtx<'_>);
    fn focus(&self) -> crate::config::keys::Focus;
}
```

- `PageCtx` 只借用应用层固定的帧视图，不提供 Store、命令发送端或可变应用状态。
  同一帧的 `on_snapshot`、布局与绘制共用这份视图。
- 通用动作只包含跨页签共享的行为。排序、折叠等专属动作在各页目录中定义，
  由 `PageAction` 包装。页面通过 `PageIntent` 表达请求，由 `app` 转译为命令或录制动作。
- 页签数量固定，`ui/pages/mod.rs` 使用枚举分发，不使用 `dyn Page`。
- 页签缓存排序/过滤结果，以域数据的 `Arc` 指针、
  排序键、过滤词为失效条件。

进程树：

- 平铺浏览、排序与普通过滤不构建树。首次进入树形视图或请求结束进程树时才构建，
  同一快照复用树，收到新进程快照时使缓存失效。

- `core/process_tree.rs` 从同一份完整进程快照构建父子关系，提供完整后代查询。
  父进程缺失、父 PID 指向自己或父进程启动时间晚于子进程时，将该节点视为根。
  检测到环时截断回边，保证每个节点最多访问一次。PPID 只能反映采样时可推断的关系。
- `ui/pages/processes/tree.rs` 负责折叠、过滤、缩进和可见行压平。
- 选中与折叠状态以 `ProcessKey` 为键，发现实例标识变化时清除旧状态。
- 过滤命中时保留祖先链，可选择同时保留后代。过滤期间展开匹配路径，禁用折叠操作，清除过滤后恢复折叠状态。
- 树形列表默认用 `Space` 切换当前分支。按 `Ctrl+Space` 时，若已有折叠分支则全部展开，否则折叠所有含子节点的分支。
- 首行上移或按 `s` 聚焦表头，左右选择可见列，`Space` 排序或反向。表头聚焦时禁止进程操作。
- 排序在同层级内生效；渲染前把可见节点压平为行，
  选中与滚动基于压平后的行。
- 结束进程树时，按已显示帧的完整进程树查询根与全部后代，去重后固定 `ProcessTarget` 集合，
  不受过滤或折叠影响。存在无法可靠识别的成员时拒绝整次请求并说明原因。
  弹窗展示根与目标数量，之后出现的新后代不在操作范围内。

性能页：

- `pages/performance/` 包含 `cpu.rs`、`memory.rs`、`disk.rs`、
  `network.rs`、`gpu.rs`。
- 分类默认收起，展开后按核心或设备浏览。按设备标识恢复选择。
- `history.window` 控制固定的可见时间范围，独立于 `history.points` 的保留上限。只绘制窗口内的样本。
- 百分比纵轴上限为 100%。内存和交换区子项分别以当前快照中的对应总容量为上限，合并视图取两者中的较大值。
  容量缺失或为零时沿用速率图的规则，取窗口内样本峰值与 1 中的较大值，再乘以 1.1。
- GPU 按 PCI 地址区分多卡；不可得字段显示 `N/A`；
  历史曲线遇到缺失点留空。
- 进程 CPU 列显示整机归一后的 0–100。

### 5.7 `events/`

- `stream.rs`：事件流，合并终端输入、定时 tick、命令结果、
  数据源停止通知等。**不合并快照**，快照直接从 store 读取。
- `input.rs`：crossterm 输入事件到内部输入事件的转换。
- `tick.rs`：重绘节拍，默认 100ms；只用于唤醒与清理过期消息。
- `channel.rs`：命令结果、录制状态、数据源停止通知等通道。

主循环直接从 Store 获取下一帧的数据。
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
rust_i18n::i18n!("src/locales", fallback = "en-US");
```

- 资源文件：`src/locales/en-US.toml`、`src/locales/zh-CN.toml`。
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

- Linux：`$XDG_STATE_HOME/taskmgr-tui/logs/`，
  默认 `~/.local/state/taskmgr-tui/logs/`。
- Windows：`%LOCALAPPDATA%\taskmgr-tui\logs\`。
- 文件名：`taskmgr-tui.YYYY-MM-DD.log`，默认保留 7 天。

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
- 不记录每帧渲染、每次快照。所有日志级别均禁止记录进程命令行原文、密钥或环境变量。
- 采样线程顶层包一层 guard；panic 时通过事件通道上报
  `SourceDown`，状态栏显示“某数据源已停止”，
  避免界面静默停在旧数据。

### 5.12 `commands/`

- `command.rs` 定义写命令、命令 ID 和 `CommandDone`。
- `executor.rs` 管理有界队列、串行执行、截止时间、取消和结果回送。
- `policy.rs` 封装由 `dispatch` 与执行器共享的只读策略，切换规则见 §9。
- `process.rs`、`service.rs`、`startup.rs` 负责各类操作的编排与结果映射。系统调用留在 `sources/`。

```rust
pub enum Command {
    KillProcess { target: ProcessTarget, force: bool },
    KillProcesses { targets: Vec<ProcessTarget>, force: bool },
    ServiceAction { name: String, action: ServiceAction },
    StartupToggle { key: StartupKey, enable: bool },
}
```

队列满时立即告知用户命令未入队。每条已接收命令产生一个最终结果，包括退出时的取消。
批量操作逐目标检查策略，分别统计成功、跳过、取消与失败。只有观察到目标状态变化
才报告成功，超时单独说明。结果标明受影响的数据域，由 `app` 请求刷新。

进程操作按以下顺序核验身份。

1. 采样时，平台适配器将原生实例标识与对应的进程条目一起发布。
   不能可靠关联时不生成可写目标。不得在确认后仅凭 PID 补取原始标识。
2. 执行时，`sources/linux/process.rs` 或 `sources/windows/process.rs` 打开稳定进程句柄，
   核验它对应的实例与已固定的目标一致。验证、执行和等待期间保持对同一实例的引用。
3. 目标已退出或身份不符时跳过。无法可靠核验、权限不足或平台不支持时明确拒绝，
   禁止回退到仅按 PID 操作。执行器将剩余时间预算传给平台层。

## 6. 数据流

```text
sources ──> collect ──> Store ──> update_frame ──> app ──> UI
                          └──> view ──> Recorder ──> recordings/*.jsonl

UI ──> PageIntent ──> app/dispatch ──> commands ──> sources（写操作）
                           ▲              │
                           └─ CommandDone ┘
```

主循环（`app/run.rs`）按以下顺序处理事件。

1. 首次绘制前取得初始帧。之后从事件流取输入、tick、命令结果或数据源通知。
2. 输入针对最近一次成功绘制的帧处理。按焦点路由动作，根据当时的选中行和完整快照
   生成意图。需要确认时把目标存入弹窗，禁止按新快照的行号重新查找目标。
3. `dispatch` 处理意图和确认结果，按策略提交命令。收到 `CommandDone` 时更新提示，
   按需发送 `RefreshNow`。命令执行不阻塞 UI。
4. 根据路由后的活动页签调用一次 `Store::update_frame(...)`，
   按域更新帧并在需要时通知页面绘制。绘制成功后才处理下一次输入，绘制失败则退出。

约束：

- 渲染不得阻塞在采集上；采集慢时界面保持可响应。
- Store 仅保留最新值，不维护快照队列。应用层保留已显示帧以处理输入。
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
- 键位：页面报告当前焦点，动作与适用范围在 `config/keys.rs` 中统一声明。

页签实现细节留在各自目录，`ui/pages/mod.rs` 只负责枚举注册与转发。
`app/tabs.rs` 只保存页签元数据（顺序），
避免两处注册表分叉。

### 状态划分

| 状态 | 归属 | 生命周期 |
|---|---|---|
| 当前页签、弹窗栈、输入焦点、退出标志 | `app/state.rs` | 整个进程 |
| 录制状态、已显示帧、状态栏消息 | `app/state.rs` | 整个进程 |
| 只读策略 | `commands/policy.rs`，应用与执行器共享 | 整个进程 |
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
7. `ui/pages/mod.rs` 与 `app/tabs.rs`：注册页签和标题。动作键位在 `config/keys.rs` 中注册。
8. 有写操作时，在 `commands/` 定义命令和执行逻辑，并在 `app/dispatch.rs` 处理意图。
9. `src/locales/*.toml`：补充页签与列标题文案。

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
- 写命令使用有界队列，已接收的命令不允许静默丢弃。采样控制使用独立通道。
- 快照采用 latest-value，不积压。
- 采样线程的 panic 必须被主线程感知，避免界面停在旧数据上。

## 9. 配置

配置优先级：内置默认值 < 配置文件 < 命令行参数。

配置文件位置：

- Linux：`~/.config/taskmgr-tui/config.toml`
- Windows：`%APPDATA%\taskmgr-tui\config.toml`

`config/default.toml` 通过 `include_str!` 编译期嵌入，作为内置默认值。

配置示例：

```toml
[ui]
language = "auto"          # auto | en-US | zh-CN
theme = "default"          # default | amber | violet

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
window = "60s"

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

[keybindings.global]
quit = "q"
refresh = ["r", "F5"]
reload = "R"
language = "L"
record = "o"
next_tab = "Tab"
prev_tab = "Shift+Tab"

[keybindings.processes]
record = "O"
fold_all = "Ctrl+Space"

[keybindings.list]
page_up = ["PageUp", "Ctrl+Up"]
page_down = ["PageDown", "Ctrl+Down"]
filter = "f"
# 其余键位按同样格式覆盖；冲突时记录 warning 并保留默认值
```

约定：

| 场景 | 生效规则 |
|---|---|
| 首次启动，默认路径没有配置文件 | 使用内置默认值 |
| 启动时已有配置无法读取、整份 TOML 无法解析或显式指定的文件不存在 | 使用默认值并强制只读，明确提示原因 |
| 普通项类型或取值非法 | 仅该项回退默认值，记录警告 |
| 启动时 `[safety]` 类型、字段名或值非法 | 强制只读并启用危险操作确认，提示修正 |
| 重载时文件缺失、读取或解析失败、安全配置非法 | 保留上一份生效配置，提示失败 |
| 命令行指定只读 | 始终只读，配置重载不能覆盖 |

- 先解析 TOML 结构再逐项校验，避免普通项的类型错误导致整份配置丢失。
  `ReloadConfig` 由 `app` 按原优先级应用。已启用只读时，重载必须显式给出合法的
  `readonly = false` 才可解除配置层的只读限制。
- `app` 应用主题、语言、日志级别、键位及安全策略，通过独立采样控制通道发送间隔；立即刷新和停止也不经过写命令队列。
- `dispatch` 与执行器共享安全策略。切换只读与批准开始写操作使用同一同步边界：取消待确认写操作，拒绝已排队但未开始的目标；已开始的系统调用不承诺撤销，批量操作逐目标检查。

- 语言选择同时受命令行、配置、环境变量影响，优先级见 `i18n`。
- 只读模式与危险操作确认归安全相关配置，见第 17 节。

### 9.1 里程碑 5 的运行时行为

- `R` 读取原路径，成功后取消待确认操作并更新各域周期、历史容量、可见窗口、主题、语言、键位、安全策略和日志级别。日志目录和保留天数在重启后生效。
- `L` 临时切换语言。文本输入期间保留原始字符。
- 每个采样线程读取最新周期和容量，配置更新与手动刷新共享有界唤醒通道。延长周期时在原到期时间重新检查计划，保留差分基线和已有历史。主循环在每次唤醒时检查线程退出状态，跨页提示故障。
- 写请求携带提交时的写权限版本。切换到只读时使之前的版本失效，即使随后恢复可写，旧请求中尚未开始的目标也会取消。
- `logging.rs` 通过 `tracing-appender` 后台写入，按 UTC 日期滚动，仅清理超期且符合本程序日期命名的日志。相同采样错误和慢采样每域每分钟最多报告一次。

#### 设置页的扩展方式

- `ui/pages/settings/` 中的 `state.rs` 负责导航与编辑，`view.rs` 绘制分类栏、设置项和快捷键分组框。`Pages` 管理设置页的打开、绘制和关闭，保留底层监控页及采样域。浏览时按 `Focus::Settings` 解析分类与列表导航，并复用全局页签切换键。选项编辑用独立的 `Focus::SettingsOption`，允许与分类切换共用左右键。文本编辑和按键捕获直接处理输入。退出设置后恢复监控页导航。

- `F3` 打开时，`config/editor.rs` 递归遍历编译时内置的 `default.toml`，再合并当前文件。每个有直接字段的表形成一个分类，普通嵌套表独立显示，`keybindings.*` 统一归入「快捷键」一级入口，居中的分组标题从表路径生成。按路径分段写回，保留带点的键名。
- 新增普通配置时，在默认表中添加字段和默认值即可生成编辑项。字符串、布尔值、整数、浮点数、日期时间和数组按 TOML 类型解析。内联表递归展开，表数组不提供逐条编辑。用户文件中的扩展字段也会在下次打开时显示。安全项和快捷键只展示默认配置中注册的字段。
- 两份语言文件可添加 `settings.fields.<表路径>` 和 `settings.fields.<表路径>.<键名>`。缺少翻译时显示原表名或键名。有限选项可在 `Kind::Choices` 中引用与运行时校验共用的选项列表。
- 展示和保存独立于业务行为。新功能仍需在 `Settings::parse` 中读取并校验对应值，再接入使用该值的模块。新增快捷键还需按第 9.2 节注册动作和焦点。

### 9.2 里程碑 5.1 的键位系统

1. `config/default.toml` 定义全局、列表及各页签的默认按键。`config/keys.rs` 将配置路径、动作标识与适用焦点关联。进程表头和进程行使用不同焦点，登录会话复用列表动作。
2. `config/keys/chord.rs` 将配置字符串与终端事件规范化为相同的键码和修饰键。保留 `Ctrl+C` 退出。普通字符区分大小写，规范化 `BackTab` 与 `Shift+Tab`。
3. 只读取分组下的键位字段，旧版直接写在 `[keybindings]` 下的动作会被警告并忽略。每个动作接受字符串或非空数组。数组首项用于提示，所有项均参与路由。按焦点交集检查最终映射，允许合法交换。冲突覆盖恢复默认值，继续检查直至没有新增冲突。
4. `Page::focus` 报告页面焦点。`app/keymap.rs` 先处理紧急退出、文本输入和确认弹窗，然后按焦点查找动作。仅导航和输入允许重复按键，释放事件忽略。重载成功后换用整套新绑定。
5. `ui/widgets/chrome.rs` 按实际显示宽度排布主键和操作说明。可配置键位由动作注册表提供，翻译资源仅保存操作说明。固定的文本编辑和确认键独立处理。
6. 默认用 `PageUp` / `PageDown` 或 `Ctrl+Up` / `Ctrl+Down` 翻页。进程、服务、启动项和登录会话列表按可见行数移动，性能页按指标分类移动。各焦点的完整映射见[按键手册](KEYBINDINGS.md)。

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
taskmgr-tui/
├── Cargo.toml
├── README.md
├── config.example.toml
├── docs/
│   ├── ARCHITECTURE.md
│   └── README.md
├── src/
│   ├── main.rs
│   ├── lib.rs
│   ├── cli.rs
│   ├── app/        { mod, run, state, tabs, keymap, dispatch }
│   ├── config/     { mod, file, theme, default.toml }
│   ├── core/       { mod, action, process, process_tree, system, disk, network, gpu,
│   │                 service, startup, user, metrics }
│   ├── i18n/       { mod, lang }
│   ├── locales/    { en-US.toml, zh-CN.toml }
│   ├── sources/
│   │   ├── { mod, traits, factory, error }
│   │   ├── sysinfo/ { mod, system, process, disk, network, gpu }
│   │   ├── linux/   { mod, process, service, startup, session }
│   │   └── windows/ { mod, process, service, startup, session }
│   ├── collect/    { mod, sampler, snapshot, diff, history, store }
│   ├── commands/   { mod, command, executor, policy, process, service, startup }
│   ├── replay/     { mod, reader, analysis, view }
│   ├── record/     { mod, recorder, format, headless }
│   ├── ui/
│   │   ├── { mod, theme, layout }
│   │   ├── widgets/ { chrome, data_table, sparkline, gauge, tab_bar, dialog,
│   │   │             popup, input, status_bar, legend, entry_list, filter, selection }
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
   有写操作时增加 `ops.rs` 生成意图，在 `app/dispatch.rs` 和 `commands/` 接入命令。
4. 实现 `Page` 契约，声明 `PageAction` 与焦点。在 `config/keys.rs` 注册动作并在 `config/default.toml` 设置默认键位。
5. 在 `ui/pages/mod.rs`、`app/tabs.rs` 注册。
6. 在 `src/locales/` 补标题与列名。

### 新增平台（例如 macOS）

1. sysinfo 覆盖的数据域无需改动。
2. 在 `sources/` 下新增 `macos/`，实现进程身份核验与控制、服务、启动项、登录会话等原生部分。
3. 在 `sources/factory.rs` 增加 `cfg(target_os = "macos")` 分支。
4. 在 `Cargo.toml` 增加 `[target.'cfg(target_os = "macos")'.dependencies]`。
5. 若某项能力不可用，返回 `Unsupported`，并验证该平台的降级行为。

### 新增语言

1. 在 `src/locales/` 新增 `<tag>.toml`。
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
  - `core/process_tree.rs` 的进程树构建与后代查询，进程页的排序、过滤、折叠。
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
- **验收场景**：
  - 绘制 A 后发布 B 并改变排序，输入仍绑定 A 的目标。确认期间复用 PID，即使启动秒相同也不得操作新实例。
  - 父进程晚于子进程时断开父子关系。树操作包含原快照的折叠后代，不包含确认期间出现的新后代。
  - 刷新成功即使内容相同也更换数据句柄。失败保留旧值和两个时间，不追加历史，恢复后清除提示。
    交错发布与读取时，帧内快照与历史保持同一发布进度。分别验证空列表、无权限与平台不支持。
  - 配置文件损坏时启动只读，重载失败保留原配置，命令行只读始终有效。
    只读切换拒绝未开始的目标。采样线程 panic 或结果通道满时退出仍恢复终端。
  - Headless 显式 `--interval 100ms` 时写入间隔为 100ms，系统采样钳制到 250ms。
    TUI 录制期间性能与进程域使用配置间隔，重载后的间隔变化写入样本。
  - 逐行解析 §5.4 示例，验证 header 的域间隔、两个网络样本共享 `source_t`、
    第二个进程值为空且 `dropped` 为零。模拟错过一次写入，验证 `dropped` 加一。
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
  - 历史追加、图表取点与大量序列下 `update_frame` 的持锁时间。

[benches/](../benches/) 下的三个 Criterion 基准目标使用库的公开接口和合成数据。Criterion 仅作为开发依赖。

```sh
cargo bench
cargo bench --bench processes
cargo bench --bench performance
cargo bench --bench store
```

Criterion 自动预热、采样并与本机上次结果比较，默认 HTML 报告位于 `target/criterion/report/index.html`。
`cargo test --all-targets` 会以测试模式检查各基准，无需完整计时。
Criterion 的间接依赖 `alloca` 包含 C 代码。交叉检查 `--all-targets` 时，需为目标平台配置 C 编译器和归档工具。

进程页使用 120×40 的测试终端，包含移动选择和绘制，不含真实终端 I/O。
历史基准在 256 个逻辑核心、1000 个历史点下测量发布和增量取帧。取帧时间包含读锁获取与释放，可作为无竞争时持锁耗时的上界。
图表基准单独测量从整机 CPU 历史中提取 1000 个曲线点的耗时。耗时用于同机比较，不设 CI 时间阈值。

## 16. 性能考虑

- 各采样组独立执行系统读取，只在发布到 Store 时短暂竞争写锁。
- CPU 与进程使用两个独立 `System` 实例，避免进程刷新拖慢 CPU 曲线。
- Store 使用 latest-value，不排队；UI 帧开始时克隆 `Arc` 句柄，
  绘制期间不持锁。
- 成功刷新时为该域发布新数据句柄，不为复用句柄而深比较整个列表。
  增量同步按历史点的共享句柄识别重叠区间，同一时间戳的不同样本分别保留。
  未刷新或失败时复用原数据。只复制当前页需要的历史范围，录制器不复制历史。
- 页签缓存排序/过滤结果，以 `Arc::ptr_eq` + 排序键 + 过滤词失效。
- 历史使用固定容量环形缓冲，内存有界。
- sysinfo 进程刷新使用 `ProcessRefreshKind` 控制字段；
  不需要 tasks 时关闭；Headless 绑定目标进程后优先定向刷新，TUI 保持全列表刷新。
- 高频数据的格式化放到渲染时进行，不在采集时预生成字符串。
- tick 默认 100ms，只在脏状态下重绘。
- 录制写盘按行 flush，1 Hz 下开销很小；录制不参与采样。

## 17. 安全与权限

- 结束进程、停止服务、切换启动项默认需要确认；
  确认流程见 5.5。
- 只读模式禁止改变进程、服务和启动项状态，仍允许本地日志与录制。
  `dispatch` 拒绝系统写命令，执行器逐目标再次校验，热重载后立即生效。
- 权限不足时给出明确提示（`Denied`），不静默失败。
- 禁止拼接 shell 命令，Linux 服务使用 `systemctl` 参数数组。
- 进程控制通过平台原生适配器执行，身份核验要求见 §5.12。
- 判断操作成功时不能只看“信号已发送”，
  要等待目标状态变化或超时后报告。
- 录制文件可能包含进程名、exe 路径、PID：
  - 默认不记录命令行；
  - 录制文件只保存在本地；
  - 启动录制时在日志中记录路径，便于用户管理。
- 日志不记录进程命令行原文、密钥或环境变量。

## 18. 里程碑

### 18.1 初始交付（里程碑 1–7）

1. 终端生命周期 + 单页签进程列表：
   sysinfo 采集、原生进程身份核验、命令执行、确认与只读模式。
2. 分域采样 + Store/History + 性能页：
   CPU、内存、磁盘、网络、GPU。
3. 页签框架 + 进程树：
   排序/过滤缓存、折叠、详情、结束进程树。
4. 服务、启动项、登录会话：
   原生 sources、写操作与权限错误分类。
5. 配置、主题、键位、i18n、日志：
   热重载、语言切换、日志文件与采样线程健康。
6. 录制：
   headless `taskmgr-tui record`、TUI 启停、JSONL、进程级录制。
7. 跨模块回归、文档核对、Windows 交叉检查与性能调优。

### 18.2 0.1.x 后续 · 里程碑 8 — 录制回放与历史分析

里程碑 8 已在开发版实现，9–14 为后续计划。研究依据、交互示例和实验矩阵见 [0.2 研究提案](0.2-research.md)。
应用版本与本文档版本分别维护。

1. 从 `taskmgr-tui replay run.jsonl` 打开 JSONL v1，以稀疏文件偏移索引支持大文件定位。
   按文件顺序回放，用相邻样本的 `t` 差值控制播放节奏，支持暂停、逐样本移动、跳转与倍速。禁止对历史 PID 执行实时操作。
2. 各域按 `source_t` 去重，计算选区内 CPU、内存与设备速率统计，定位峰值。
   缺值留空，标记疑似时间断档和损坏行。`dropped` 仅表示整场错过的计划写入次数，无法定位漏采。
   两次录制按相对时间对齐，支持区间对比及保留单位与缺失状态的 CSV 导出。
3. 验收覆盖仅系统、附加进程、目标中途退出、重复采样时间、时钟回拨、缺少 footer 和损坏尾行。
   v1 仅能追踪指定实例，不能重建全部进程排行。

### 18.3 0.2 · 里程碑 9–13

9. **共享查询接口与应用分组**。先定义快照、字段、单位、过滤表达式和按需订阅接口。
   保留默认视图与 PPID 树，在 Windows 先验证独立的应用视图。按当前会话可见窗口、
   应用标识及可信父链归组，跨用户、跨会话或身份不明时独立显示。每个实例只计一次，
   CPU 和内存按成员求和，缺值标记部分统计，注明共享页可能重复。组行只可折叠或展开。
   用同名不同路径、父进程退出和 PID 复用验证分组与实例操作。
10. **性能与存储**。分别测量输入到 draw 返回的耗时与曲线移动观感。
    本地连续操作 100 次以 P95 ≤ 50 ms 为实验目标。对比录制开关、终端尺寸与采样周期，
    检查峰谷保留、缺样留空、空闲 CPU 与录制漏样。建立磁盘、分区、卷和挂载点的多对多映射，
    区分未分配空间与卷内可用空间。吞吐仅汇总同层唯一设备，旧录制沿用挂载点语义。
    用多挂载点、跨盘卷与热插拔验证。
11. **Network、进程详情与 System Information**。覆盖 IPv4/IPv6 的 TCP 监听、连接与 UDP 端点，
    支持过滤及与详情双向跳转，返回时恢复选择。共享端口或权限不足时保留可见端点，
    不从网卡流量推算进程流量。详情按 PID 与原生实例标识订阅历史，支持录制，敏感参数默认折叠。
    退出后冻结末帧，验证同一秒内 PID 复用不会切换实例。系统信息复用磁盘拓扑，缓存可手动刷新的静态信息，
    动态更新运行时间，区分不支持、无权限与未采集。
12. **启动项与录制管理**。两类列表分别验证写操作边界。
    - Startup 先枚举 Windows 另一注册表视图的 Run、RunOnce、登录计划任务和 Linux systemd 用户单元。
      后三类首版只读。按来源、作用域和状态筛选，单一来源失败保留其余结果。
      新增 Run 开关须通过禁用、刷新、恢复和重新登录验证，写前复核来源、作用域及版本。
    - Recordings 默认仅扫描录制目录，外部文件显式打开。后台流式计算摘要，允许取消，
      区分可读、正常结束、损坏和写入状态，复用里程碑 8 的回放与对比。导出副本禁止覆盖。
      删除仅限管理目录内已识别、确认无写入者的普通文件，跳过符号链接，确认完整路径后复核身份。
      只读模式或写入状态不明时禁用删除。验证并发录制、截断、外部替换和导出重名。
13. **只读 CLI 与 TUI 交互**。保留无参数入口、`record` 与 `replay`，新增 `query`，先支持进程与连接，
    再覆盖系统信息、磁盘、服务和启动项。
    - `--describe` 公布字段能力。TUI 与 CLI 共用过滤器，按过滤、排序、限量、选字段的顺序处理。
      速率等待有上限，超时返回空值及原因。JSON 模式 stdout 仅输出单个对象，日志走 stderr，
      默认隐藏命令行和路径。查询 schema 独立于录制格式。用同一快照核对两端结果，
      用固定样例验证无终端、语言切换、空结果、非法参数、采集失败和部分可用时的输出及退出码。
    - 命令面板复用键位配置与只读限制，统一搜索、帮助和返回行为。支持列配置、鼠标排序与滚动、
      复制、主题和视图状态恢复，清理失效实例状态。验证纯键盘、鼠标、窄终端、双语和无颜色模式。

### 18.4 0.3 · 里程碑 14 — 提取独立监视 crate

沿用 0.2 的接口，将按需采样、快照、历史、查询与过滤迁入监视 crate，由它调用平台数据源。
TUI、CLI 与录制器依赖该 crate。终端、clap、翻译、输出格式和进程控制留在应用层。
用独立 Rust 示例验证无终端单次查询、持续订阅、采样间隔与取消订阅，
覆盖权限不足和部分失败，回归 0.2 CLI 输出与 JSONL v1 回放。

### 18.5 通用验收

每个里程碑同步完成相关单元测试、集成测试和 §15 中适用的验收场景，
至少运行一次 Windows 目标检查。
平台原生模块完成后补充 Windows 实机验证。

## 附录 A. 文档变更

| 版本 | 日期 | 说明 |
|---|---|---|
| v1.8.0 | 2026-12-20 | 增加独立回放入口、稀疏索引、区间统计、对比和 CSV 导出。 |
| v1.7.0 | 2026-12-20 | 纳入里程碑 8–14，规划 0.1.x 回放与历史分析、0.2 功能扩展和 0.3 独立监视 crate。 |
| v1.6.0 | 2026-12-15 | 记录库与二进制入口拆分、Criterion 基准和同时间戳历史同步规则，核对录制期间的采样策略。 |
| v1.5.0 | 2026-12-15 | 明确分组键位、列表翻页、进程树批量折叠及内存图表纵轴规则。 |
| v1.4.0 | 2026-12-15 | 分离历史曲线与完整快照，压缩历史百分比，按录制需求采集进程扩展指标，共享用户名。 |
| v1.3.0 | 2026-12-15 | 根据页签与录制状态调度采样，按快照延迟构建进程树，性能页按域复用可见窗口内的历史。 |
| v1.2.0 | 2026-12-15 | 各页签独立实现 `Page`，由枚举统一分发。性能页按指标拆分，列表页按需复用过滤、导航、表格和确认框组件，统一状态栏样式与消息优先级。 |
| v1.1.5 | 2026-12-14 | 记录里程碑 5.1 的分组键位、焦点路由和兼容规则 |
| v1.1.4 | 2026-12-14 | 记录里程碑 5 的重载范围、语言与键位、采样健康和写权限版本 |
| v1.1.3 | 2026-12-14 | 补充里程碑 4 的独立列表采样、平台开关与结果核验 |
| v1.1.2 | 2026-12-14 | 全文应用名更新为 taskmgr-tui；移除文档索引 |
| v1.1.1 | 2026-12-14 | 记录里程碑 2 的按域历史、按需取帧、累计计数器差分及 Linux 磁盘设备匹配规则 |
| v1.1.0 | 2026-12-14 | 独立命令层、原生进程身份核验、固定帧视图、领域进程树、采样与录制间隔、只读回退及验收规则 |
| v1.0.0 | 2026-12-07 | 基于设计讨论形成基线：sysinfo 数据源、分域采样、latest-value store、进程树、后台录制、GPU、i18n、日志与安全约定 |
