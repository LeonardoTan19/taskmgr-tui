# taskmgr-tui 架构设计

## 1. 概述

taskmgr-tui 是一个运行在终端里的跨平台任务管理器，支持 Windows 与 Linux。
界面基于 ratatui，输入与终端控制基于 crossterm，采用多页签布局，
提供进程查看与管理、系统性能监控、服务管理、启动项和登录用户查看，
支持实时录制与离线回放分析。

系统指标主要由 sysinfo 采集。服务、启动项、登录会话和需要可靠进程身份的操作
由 `sources/` 下的平台适配器提供。终端控制由 `terminal/` 管理。

本文档描述项目的分层结构、模块职责、数据流、扩展方式与关键设计取舍。
分层、依赖方向、数据语义与验收场景是设计约束。目录和 Rust 片段用于说明职责，
示例省略了部分类型与字段。设计约束变化时，先更新本文档，再修改代码。

后续计划见[开发路线图](ROADMAP.md)，发布记录见 [CHANGELOG](../CHANGELOG.md)。

## 2. 设计目标与非目标

### 目标

- 一套代码同时运行于 Windows 与 Linux。
- 多页签界面，页签之间低耦合，可独立开发与测试。
- 系统数据采集和写操作的平台实现集中在 `sources/`。
- 分域采样：不同数据源可以配置不同的刷新频率。
- 采集与渲染解耦，界面在采集变慢时仍然流畅。
- 进程页提供平铺与 PPID 树视图，Windows 另支持应用分组。
- CLI 与 TUI 共用 JSONL 录制格式，离线回放与实时采样隔离。
- 中英文界面、文件日志、只读模式。
- 结构可预测：新增页签或数据源只改固定的几处文件。

### 非目标

- 不做 GUI / Web / 远程监控，仅本机 TUI 与本地录制。
- 不做运行时插件加载（动态库 / WASM）；扩展通过编译期模块与 trait 完成。
- 不将回放数据注入实时 Store，历史 PID 不参与实时操作。
- 不引入 async 运行时，采用“线程 + 不可变快照 + 通道”。
- 不做硬件温度、风扇、电压等传感器展示（GPU 温度也不做）。
- 进程树只表达 PPID 父子关系。Windows 应用分组独立投影，不参与终止范围计算。

## 3. 核心原则

1. **单向数据流**

   `sources` → `collect` → `store/history` → `ui`。
   数据只朝一个方向流动；UI 不直接调用采集或系统调用。
   录制器是 store 的只读消费者，不参与采样。

2. **系统采集与控制的平台边界**

   在 `sources/` 中调用原生接口、解析平台数据并核验操作目标。领域模型在各平台保持一致。
   配置与界面可以按平台启用功能，例如 Windows 应用分组及其按需订阅。
   默认目录、本地时间、退出信号和操作提示也可以按平台适配。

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
| 入口层 | `main.rs`, `lib.rs`, `cli.rs` | 参数解析、初始化、分派实时监控、录制与回放 | 所有层 |
| 应用层 | `app/` | 全局状态、页签注册、主循环、动作分发、键位映射、录制控制 | `core`, `config`, `collect`, `query`, `commands`, `record`, `ui`, `i18n`, `events`, `common` |
| 配置层 | `config/` | 配置定位、加载、默认值、主题原始值 | `common` |
| 领域层 | `core/` | 领域类型、字段注册、进程树算法、操作目标，无 IO | `common`, `query::field` |
| 数据源层 | `sources/` | sysinfo 适配、平台原生数据源、写操作 | `core`, `common` |
| 查询层 | `query/` | 字段协议、解析字段条件、文本匹配和组合查询 | 标准库 |
| 采样层 | `collect/` | 分域采样、差分、历史、共享快照、快照查询与按需订阅 | `core`, `sources`, `common`, `query` |
| 命令层 | `commands/` | 写命令、执行队列、安全策略、结果 | `core`, `sources`, `common` |
| 回放层 | `replay/` | 离线回放、区间分析与导出 | `i18n`, `record` |
| 记录层 | `record/` | 会话录制、JSONL 格式、headless 入口 | `core`, `collect`, `config`, `common` |
| 渲染层 | `ui/` | 布局、组件、页签绘制、页面契约 | `core`, `config`, `collect`, `query`, `i18n`, `common` |
| 事件层 | `events/` | 终端输入与轮询超时 | `crossterm` |
| 终端层 | `terminal/` | raw mode、备用屏幕、鼠标捕获、恢复 | `crossterm` |
| 国际化层 | `i18n.rs` | 语言选择、rust-i18n 初始化、运行时切换 | 无 |
| 通用层 | `common/` | 字节格式化、名称清理、本地时间、限时回收线程 | 无 |

主要依赖如下，箭头指向被依赖的模块。完整依赖范围以表格为准，禁止循环依赖。

```text
main ──> app ──> ui ──────────> collect ──> sources ──> core ──> common
 │        ├──> record ────────> collect
 │        ├──> commands ──────> sources
 │        ├──> events ────────> crossterm
 │        └──> config, i18n
 ├──> terminal ──> crossterm
 └──> record（headless 模式）
```

关键约束：

- 系统数据采集和写操作遵循 §3 的平台边界。
- `events` 不依赖 `app`；它只产出终端输入和 tick，
  按键到动作的转换由 `app/keymap.rs` 完成，避免 `app ↔ events` 环。
- `ui` 不依赖 `app`、`sources`、`record`、`commands`。只使用 `collect` 提供的只读视图类型。
- `collect` 与 `commands` 分别管理采样和写操作，互不依赖。
  `app` 收到命令结果后向受影响的采样组请求刷新。
- `record` 不依赖 `ui`；TUI 的录制启停由 `app` 控制，
  录制状态存放在应用状态中供状态栏读取。
- 主循环由 `app/run.rs` 持有，`main.rs` 只调用 `taskmgr_tui::run()`。`lib.rs` 负责初始化与模式选择，默认只提供应用入口 `run()`。启用 `bench` 时通过 `taskmgr_tui::bench` 导出基准所需的内部类型，启用 `query` 时通过 `taskmgr_tui::query` 提供查询引擎，`taskmgr_tui::query::field` 提供通用字段接口，根模块导出模型、快照和端点采样函数。

## 5. 模块职责

### 5.1 `core/`

统一的领域模型与纯计算逻辑，不包含 IO。

| 文件 | 内容 |
|---|---|
| `core/mod.rs` | 页签域、变更目标、数据源错误 |
| `core/entry.rs` | 通用列表条目、状态和可查询字段 |
| `core/endpoint.rs` | 套接字、持有者、网络行与可查询字段 |
| `core/process.rs` | 进程条目、可查询字段、展示键 `ProcessKey` 与操作目标 `ProcessTarget` |
| `core/process_tree.rs` | 父子关系、环检测、完整后代查询 |
| `core/metrics.rs` | CPU、内存、磁盘、网络、GPU 指标与计数器 |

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
- `EntryStatus` 的通用状态由 `ui/text.rs` 翻译。服务状态使用 `ServiceState`，启动项用可选布尔值表示开关，WTS 会话用 `SessionState`。utmp 的终端名和未识别的服务状态用 `Native(String)` 原样展示。

### 5.2 `sources/`

数据源层，负责“从哪里读取系统数据”和“如何执行写操作”。

- `sources/mod.rs` 定义进程、服务、启动项与会话接口，选择平台模块，提供进程构造函数和 `Native` 适配器。`sources/change.rs` 分派服务与启动项写请求并核验启动项变化。
- `sources/sysinfo/process.rs` 实现进程采样，`sources/sysinfo/performance.rs` 定义并实现性能接口与构造函数，经 `sources/mod.rs` 导出。
- `linux/` 和 `windows/` 各自提供进程控制、服务、启动项、会话和存储适配。Windows 存储的原生调用与缓冲区解析分别在 `sources/windows/storage/native.rs` 和 `sources/windows/storage/parse.rs`。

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
- 采样线程与命令执行线程独立使用数据源。GPU 采样线程持有 `Gpus`，只发布纯数据 `GpuInfo`。线程的创建、调度和停止归调用方。

sysinfo 覆盖情况：

| 数据 | sysinfo | 补充实现 |
|---|---|---|
| CPU / 内存 | 是 | — |
| 进程列表、父子关系、CPU、内存 | 是 | — |
| 进程命令行、可执行文件、cwd | 是（受权限限制） | — |
| 进程身份核验与结束 | 仅凭 sysinfo 的 PID 和秒级启动时间不足以确认身份 | Linux / Windows 原生进程适配器 |
| 磁盘容量与 IO | 是 | Linux 通过 sysfs 与 mountinfo 关联设备、分区和挂载点，按设备号匹配 `/proc/diskstats`。实时总览按底层设备去重，JSONL v2 记录设备层级和挂载点 |
| 网络接口与流量 | 是 | — |
| GPU 使用率与显存 | 是（部分平台/驱动可能返回 `None`） | — |
| 服务 | 否 | Windows SCM / Linux systemctl |
| 启动项 | 否 | 注册表 + Startup 文件夹 / XDG autostart |
| 登录会话 | 否 | Windows WTS / Linux utmp |

原生实现要点：

- Linux 服务：调用 `systemctl` 子进程，参数数组，不经过 shell；
  设置 `LC_ALL=C`、`--no-pager`、`--no-legend`、`--plain`，
  `stdin` 置空，操作设超时；输出解析函数与 IO 分离，便于用 fixtures 测试。
- Linux 服务将 `active/running` 映射为运行中，`active/exited` 等其他活动状态显示为活动。状态列使用译文，描述列附带原始状态组合，两者都可过滤。操作资格仍取决于原始加载和活动状态。
- Windows 服务：通过 `windows-rs` 操作 Service Control Manager。
- Linux 启动项使用 XDG autostart（`~/.config/autostart`、`/etc/xdg/autostart`）。
- Windows 启动项：注册表 Run 键与 Startup 文件夹。
- Linux 登录会话：utmp；Windows：WTS 会话枚举。

服务、启动项和登录会话各用一个采样线程，分别发布只保留最新值的 `DomainView<Vec<Entry>>`。网络端点按持有者拆分为 `EndpointRow`，保留结构化地址、端口和进程信息，服务、启动项、登录会话和网络页共用 `ui/widgets/data_table.rs`。每列声明标题、宽度与单元格取值函数，界面仅为可见行生成表格单元格。
三个页签分别在 `pages/services/`、`pages/startup/`、`pages/users/` 选择快照域、定义列和可用操作。
各页签实现 `Page`，各自持有列表状态。过滤、导航、表格和确认框由 `ui/widgets/` 提供，页签可独立替换其中任一部分。
`Entry.change` 保存可执行的目标与方向。会话、过渡中的服务和未知开关状态不提供写动作。
命令线程在十秒期限内核对服务状态或启动项版本，写入后查询实际状态。服务调用超时后系统仍可能继续处理请求。
Linux XDG 写操作使用用户级覆盖文件和同目录原子替换。Windows 保留 Run 和 Startup 原件，
仅切换可识别的 `StartupApproved` 开关。
- 权限不足必须归类为 `Denied`，不能静默失败，也不能用 shell 拼接命令。

### 5.3 `collect/`

把“读取系统信息”变成“可被 UI 消费的快照”。

- `collect/sampler.rs`：按域组织采样源、刷新计划和订阅。
- `collect/worker.rs`：采样线程的创建、唤醒、间隔控制、发布与故障隔离。
- `collect/diff.rs`：磁盘和网络速率差分、性能指标校验。
- `collect/history.rs`：将完整性能数据投影为紧凑的图表历史点，缓冲区由 `collect/store.rs` 维护。
- `collect/store.rs`：定义 `Store`、`Snapshot`、`DomainView` 和 `SampleState`，负责发布数据和读取帧。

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
| startup | 启动项 | 60s | 原生 |
| sessions | 登录会话 | 30s | 原生 |
| endpoints | 网络端点，仅网络页采样 | 复用 networks | Linux procfs / Windows IP Helper |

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
pub struct Store {
    snapshot: RwLock<Snapshot>,
    pub(crate) subscriptions: Subscriptions,
}

pub struct DomainView<T, H = ()> {
    pub history: VecDeque<(Instant, Arc<H>)>,
    pub data: Option<Arc<T>>,
    pub sampled_at: Option<SystemTime>, // 最近一次成功采样的时间
    pub sampled_instant: Option<Instant>, // 与 sampled_at 同次成功时记录
    pub interval: Duration, // 采样线程当前生效的计划间隔
    pub state: SampleState,
}

pub enum SampleState { Pending, Ready, Failed(SourceError), Stopped }
```

`Snapshot` 对每个采样域保存一个 `DomainView<T, H>`。生产者在锁外构造数据与历史点，
在同一短写锁内发布该域的数据、时间、状态并追加对应历史点。旧数据的释放移到锁外。

| 采样结果 | 状态 | 数据与两个成功时间 | 历史 |
|---|---|---|---|
| 尚未采样 | `Pending` | 均为空 | 不追加 |
| 成功，包括空列表 | `Ready` | 发布新 `Arc`，同时更新两个时间 | 追加本次采样点 |
| 平台不支持、拒绝访问或读取失败 | `Failed(kind)` | 保留上次成功值，没有则为空 | 不追加 |
| 线程异常退出 | `Stopped` | 同上 | 不追加 |

- `Store::view()` 在一次读锁内复制性能和进程域的句柄与元数据，供录制器使用，不复制历史。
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

- 完整快照供当前详情和 JSONL v2 录制使用。仅 TUI 的四个性能域生成历史点，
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
- 磁盘与网络差分在 `collect/diff.rs`，进程 CPU 归一化在 `sources/sysinfo/process.rs`。

### 5.4 `record/`

独立的性能录制层。它不是 TUI 历史曲线的持久化，而是“一次录制 = 一个会话文件”。

- `record/recorder.rs`：录制线程、读取 store、启停控制。
- `record/format.rs`：JSONL v2 的 header / sample / footer 定义与写入。
- `record/headless.rs`：CLI 录制入口。

基本行为：

- 写入间隔取 CLI `--interval` 或 `[record].interval`，会话开始后固定。
  录制线程按单调时钟调度，每次从 `Store::view()` 取最新值写盘。
- Headless 模式下，显式传入 `--interval` 时，`record/headless.rs` 同时把该值作为各启用域的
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

#### JSONL v2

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
{"kind":"header","schema":2,"app":"taskmgr-tui 0.1.0","started_at":1790000000000,"interval_ms":1000,"sampling_intervals_ms":{"networks":2000,"process":1000},"os":"linux","arch":"x86_64","domains":["networks","process"],"target":{"pid":1234,"start_time":1789999900000,"name":"game","exe":"/opt/game"}}
{"kind":"sample","seq":1,"t":1790000001000,"networks":{"state":"ready","source_t":1790000000900,"items":[{"id":"eth0","rx_bps":1000000,"tx_bps":200000}]},"process_meta":{"state":"ready","source_t":1790000000950},"process":{"pid":1234,"start_time":1789999900000,"name":"game","exe":"/opt/game","cpu":25.0,"memory":2147483648,"virtual_memory":8589934592,"read_bps":4096,"write_bps":8192}}
{"kind":"sample","seq":2,"t":1790000002000,"networks":{"state":"ready","source_t":1790000000900,"items":[{"id":"eth0","rx_bps":1000000,"tx_bps":200000}]},"process_meta":{"state":"ready","source_t":1790000001950},"process":null}
{"kind":"footer","ended_at":1790000002100,"samples":2,"duration_ms":2100,"dropped":0}
```


- `system.data` 包含 `cpu`、`cores`、`memory_used`、`memory_total`、`memory_available`、`swap_used` 和 `swap_total`。
  `disks`、`networks`、`gpus` 用 `items` 数组列出设备，每项包含 `id` 和 `name`。
- 单位固定：字节、字节/秒、百分比 0–100。
- 时间戳为 epoch 毫秒（UTC）。
- 只读写 `schema: 2`，回放在读取文件头时拒绝其他版本。
- `disks.items` 的 `kind` 为 `device`、`partition`、`virtual` 或 `volume`。`parent` 指向父项 ID，`backing` 列出关联设备名称。`filesystem` 为已识别的文件系统类型。`available` 只表示卷内可用字节，`unallocated` 表示估算的分区外字节，无法确定或不适用时为 `null`。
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

- `replay/reader.rs` 逐行扫描 v2，每 64 个有效样本记录文件偏移、上次时间和累计时间。
  相邻 `t` 的非负差值构成相对时间轴。回拨按零间隔处理，超过两倍写入周期标记疑似断档。
  跳过损坏行。缺少有效 footer 时仍允许回放，无法据此确定丢弃数。
- `replay/view.rs` 按单调时钟控制播放，使用独立的[回放按键](REPLAY.md#回放按键)。
- `replay/analysis.rs` 按相对时间闭区间扫描，连续相同 `source_t` 的 ready 样本按域只计一次。
  峰值位置采用首次出现的相对写入时间。对比按相同指标与设备 ID 配对，单侧缺失显示占位符。
  CSV 按文件 A、B 顺序保留逐次写入的源时间、状态、单位与原始数值。

### 5.5 `app/`

- `app/run.rs` 驱动主循环，执行 `Effect` 并处理命令结果。
- `app/recording.rs` 负责录制目标绑定、启停和结果提示。
- `app/settings.rs` 应用界面配置，重载时更新安全策略和日志设置。
- `app/messages.rs` 生成命令提交与执行结果提示。
- `app/keymap.rs` 定义全局 `Action`。先处理紧急退出，再处理设置、文本编辑和确认状态，按焦点解析键位。
- `app/tabs.rs` 根据 `Domain::ORDER` 计算相邻页签。
- `app/dispatch.rs` 定义 `State` 与 `Effect`，分发输入并转发设置操作。
- `app/confirmation.rs` 从 `PageIntent` 和已显示帧固定目标，管理待确认的 `Pending`，检查只读状态和确认框可见性。
- `app/dispatch/tests.rs` 覆盖按键、鼠标、页签切换与确认流程。

一次只保留一个待确认操作。确认时从已保存的目标构造 `Request`，取消时丢弃目标。
鼠标写操作始终需要确认。键盘可按配置跳过确认，仍须通过只读与身份检查。
录制由 `State.recording` 持有，主循环读取进度并生成状态栏消息。

### 5.6 `ui/`

- `ui/mod.rs` 导出页面和控件接口，`ui/layout.rs` 划分显示区域，`ui/theme.rs` 选择调色板，`ui/text.rs` 提供状态和错误文案。
- `widgets/` 提供通用表格（`data_table`）、条目列表（`entry_list`）、过滤（`filter`）、选择（`selection`）、滚动条（`scroll`）、页签栏和快捷键（`chrome`）、确认框（`dialog`）与状态栏（`status_bar`）。
- `ui/pages/mod.rs` 中的 `Pages` 保存页面实例，按 `Tab` 分发并管理设置页。各页分别管理局部状态和绘制。
- [页面契约](../src/ui/pages/page.rs)定义 `Page`、`PageAction`、`PageIntent`、`Dialog` 和 `PageCtx`。

`Page::render` 在进入时调用 `on_enter`，随后用同一份 `PageCtx` 调用 `on_snapshot` 和 `draw`。
`PageCtx` 借用包含可见历史的快照，另带只读标记、消息、确认内容和终止提示。
页面通过 `focus` 报告焦点，`handle` 返回 `Option<PageIntent>`。排序和过滤缓存按数据的 `Arc` 指针、排序键和过滤词失效。

进程查询与应用分组：

- Linux 启用 `query` 后可调用 `taskmgr_tui::sample_endpoints()` 同步读取当前网络命名空间的 TCP 和 UDP 表，再扫描可见进程的文件描述符，按套接字 inode 关联持有者。归属可能不完整，空列表表示未知。PID 仅供展示和过滤，不能作为进程实例凭据。Windows 通过 IP Helper 读取 TCP 和 UDP 表，按 PID 补充进程名。网络页由独立线程调用相同的采集函数，切出后暂停，端点不写入录制。
- 各列表页共用 `Query<R>`，由行类型声明可查询字段。查询语法与 Rust 接口见[查询与过滤](QUERY.md)。
- Windows 应用视图持有 `Store::subscribe_applications` 返回的订阅。最后一个订阅释放后，下一轮采样跳过窗口和应用标识查询。进程录制独立订阅详情。
- 当前会话内按 PID 去重可见无所有者的顶层窗口。相同用户 SID 和应用标识（AUMID）的窗口以最早创建的实例为组根。无标识的主窗口各自成组。
  无标识的后台进程仅沿同用户、原生创建时间严格递减的父链归组。身份不明、父链断开或应用标识冲突时独立显示。
- 每个进程计入至多一个组。按整组 CPU 和工作集求和排序，缺 CPU 标记部分统计，共享页可能重复计算。选择状态区分组和进程实例。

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

- `ui/pages/performance/mod.rs` 的 `categories!` 统一声明分类顺序、标题、采样域和指标模块。菜单子项由 `ui/pages/performance/state.rs` 按分类构建。

- `pages/performance/` 包含 `ui/pages/performance/cpu.rs`、`ui/pages/performance/memory.rs`、`ui/pages/performance/disk.rs`、
  `ui/pages/performance/network.rs`、`ui/pages/performance/gpu.rs`。
- 分类默认收起，展开后按核心或设备浏览。按设备标识恢复选择。
- `history.window` 控制固定的可见时间范围，独立于 `history.points` 的保留上限。只绘制窗口内的样本。
- 百分比纵轴上限为 100%。内存和交换区子项分别以当前快照中的对应总容量为上限，合并视图取两者中的较大值。
  容量缺失或为零时沿用速率图的规则，取窗口内样本峰值与 1 中的较大值，再乘以 1.1。
- GPU 按 PCI 地址区分多卡；不可得字段显示 `N/A`；
  历史曲线遇到缺失点留空。
- 进程 CPU 列显示整机归一后的 0–100。

### 5.7 `events/`

`events/mod.rs` 的 `next()` 轮询 crossterm，返回键盘、鼠标、尺寸变化或 `Tick`，轮询超时为 100ms。
命令结果、采样线程状态、录制进度和最新快照由 `app/run.rs` 分别读取。

### 5.8 `terminal/`

- 实时监控进入 raw mode 和备用屏幕后开启鼠标捕获，退出时先释放鼠标。离线回放不捕获鼠标。
- `terminal/mod.rs` 中的 `Session` 持有 `Restore` 守卫，离开作用域时恢复终端。
- `lib.rs` 安装进程级 panic hook，记录 UI 线程回溯，退出终端后恢复原 hook 并报告错误。
- `app/run.rs` 在主循环返回或展开后依次停止命令执行器和采样器。录制器随主循环状态释放。采样线程单独捕获可展开的 panic 并标记 `Stopped`。`panic=abort` 不提供线程级隔离。

### 5.9 `i18n.rs`

`lib.rs` 初始化翻译资源，`i18n.rs` 负责语言检测、标签解析、运行时切换与翻译查找。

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
- `i18n::select` 识别中文标签，其余回退到英文。当前语言保存在线程局部变量中，非测试环境还会调用 `rust_i18n::set_locale`。
- 静态文案用 `tr`，含占位符的文案用 `msg!`，例如 `msg!("status.exited", pid = pid)`。

- 数值、单位、时间格式不随语言变化；
  `KiB/MiB/GiB` 与小数点保持固定，只有文案走 i18n。
- 中文宽字符宽度交给 ratatui 的 Unicode width 处理。

### 5.10 `common/`

- `common/mod.rs` 提供字节格式化、名称清理和限时等待线程退出的辅助函数。
- `common/local_time.rs` 负责平台本地时间转换。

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
- 采样线程异常退出后，主循环通过 `Sampler::stopped()` 发现故障并提示。

### 5.12 `commands/`

- `commands/mod.rs` 定义 `Request`、`SubmitError` 和 `CommandDone`。
- `commands/executor.rs` 管理有界队列、串行执行、截止时间、取消和结果回送。
- `commands/policy.rs` 封装只读策略，切换规则见 §9。
- `Request::Processes` 携带一组 `ProcessTarget`，通过 `ProcessControl` 执行。服务和启动项使用 `Request::Change`，由 `sources::apply` 分派。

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

主循环（`app/run.rs`）每轮按以下顺序处理。

1. 检查命令结果、线程状态和录制进度，更新提示。收到 `CommandDone` 后调用 `Sampler::refresh` 请求刷新受影响的域。
2. 按活动页签、订阅和录制状态调整采样，调用 `Sampler::update_frame` 读取最新帧，按需绘制。
3. 调用 `events::next()`。输入针对最近一次成功绘制的帧处理，确认期间保留原目标。
4. 执行 `dispatch` 返回的 `Effect`。写请求交给执行器，主循环继续运行。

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

`ui/pages/mod.rs` 将 `core::Domain` 别名为 `Tab`。`Pages` 按当前页签转发操作。
`app/tabs.rs` 和 `ui/widgets/chrome.rs` 共用 `Domain::ORDER`。设置页覆盖当前页，不改变活动域。
新增页签的步骤见 §14。

### 状态划分

| 状态 | 归属 | 生命周期 |
|---|---|---|
| 当前页签、设置页与各页实例 | `ui/pages/mod.rs` 的 `Pages` | 实时主循环 |
| 待确认操作、录制句柄、已显示帧 | `app/dispatch.rs` 的 `State` | 实时主循环 |
| 状态栏提示、重绘标记 | `app/run.rs` | 实时主循环 |
| 只读策略 | `commands/policy.rs` | 执行器生命周期 |
| 焦点、选中行、排序键、过滤词、折叠状态、滚动位置 | 各页签的状态模块 | 页签实例 |
| 最新快照与历史缓冲 | `collect/store.rs` | Store 生命周期 |
| 配置、主题 | `config/`、`ui/theme.rs` | 启动时加载，命令触发重载 |

## 8. 事件与刷新模型

- **输入事件**由 crossterm 提供。点击按上一帧的布局、滚动偏移和可见行定位。底栏、编辑器和确认框在绘制时记录可点击区域，底栏分页只响应当前可见的操作。
  列表导航不提交写命令。鼠标发起的进程、服务和启动项变更始终经过确认，键盘操作遵循 `confirm_dangerous`。编辑或确认期间屏蔽底层页面的鼠标输入，未改变界面的鼠标移动不触发重绘。
- **定时事件**：轮询超时后返回 tick（100ms），用于唤醒主循环、
  清理过期状态栏消息、检查录制状态。
- **命令结果**：写操作执行完成后回送 `CommandDone`。
- **数据源状态**：主循环轮询 `Sampler::stopped()`。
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
process_view = "list"      # list | tree | apps（仅 Windows 支持 apps）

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

### 9.1 配置重载与运行时状态

- `R` 读取原路径，成功后取消待确认操作并更新各域周期、历史容量、可见窗口、主题、语言、键位、安全策略和日志级别。日志目录和保留天数在重启后生效。
- `ui.process_view` 决定启动视图。重载时若该值未变，保留用户通过 `t` 选择的视图。
- `L` 临时切换语言。文本输入期间保留原始字符。
- 每个采样线程读取最新周期和容量，配置更新与手动刷新共享有界唤醒通道。延长周期时在原到期时间重新检查计划，保留差分基线和已有历史。主循环在每次唤醒时检查线程退出状态，跨页提示故障。
- 写请求携带提交时的写权限版本。切换到只读时使之前的版本失效，即使随后恢复可写，旧请求中尚未开始的目标也会取消。
- `logging.rs` 通过 `tracing-appender` 后台写入，按 UTC 日期滚动，仅清理超期且符合本程序日期命名的日志。相同采样错误和慢采样每域每分钟最多报告一次。

#### 设置页的扩展方式

- `ui/pages/settings/` 中的 `ui/pages/settings/state.rs` 负责导航与编辑，`ui/pages/settings/view.rs` 绘制分类栏、设置项和快捷键分组框。`Pages` 管理设置页的打开、绘制和关闭，保留底层监控页及采样域。浏览时按 `Focus::Settings` 解析分类与列表导航，并复用全局页签切换键。选项编辑用独立的 `Focus::SettingsOption`，允许与分类切换共用左右键。文本编辑和按键捕获直接处理输入。退出设置后恢复监控页导航。

- `F3` 打开时，`config/editor.rs` 递归遍历编译时内置的 `default.toml`，再合并当前文件。每个有直接字段的表形成一个分类，普通嵌套表独立显示，`keybindings.*` 统一归入「快捷键」一级入口，居中的分组标题从表路径生成。按路径分段写回，保留带点的键名。
- 新增普通配置时，在默认表中添加字段和默认值即可生成编辑项。字符串、布尔值、整数、浮点数、日期时间和数组按 TOML 类型解析。内联表递归展开，表数组不提供逐条编辑。用户文件中的扩展字段也会在下次打开时显示。安全项和快捷键只展示默认配置中注册的字段。
- 两份语言文件可添加 `settings.fields.<表路径>` 和 `settings.fields.<表路径>.<键名>`。缺少翻译时显示原表名或键名。有限选项可在 `Kind::Choices` 中引用与运行时校验共用的选项列表。
- 展示和保存独立于业务行为。新功能仍需在 `Settings::parse` 中读取并校验对应值，再接入使用该值的模块。新增快捷键还需按第 9.2 节注册动作和焦点。

### 9.2 键位系统

1. `config/default.toml` 定义全局、列表及各页签的默认按键。`config/keys.rs` 将配置路径、动作标识、适用焦点、配对提示与长按重复规则关联。测试双向核对注册路径和默认配置，并检查焦点冲突及按键手册中的默认值。进程表头和进程行使用不同焦点，登录会话复用列表动作。
2. `config/keys/chord.rs` 将配置字符串与终端事件规范化为相同的键码和修饰键。保留 `Ctrl+C` 退出。普通字符区分大小写，规范化 `BackTab` 与 `Shift+Tab`。
3. 只读取分组下的键位字段，旧版直接写在 `[keybindings]` 下的动作会被警告并忽略。每个动作接受字符串或非空数组。数组首项用于提示，所有项均参与路由。按焦点交集检查最终映射，允许合法交换。冲突覆盖恢复默认值，继续检查直至没有新增冲突。
4. `Page::focus` 报告页面焦点。`app/keymap.rs` 先处理紧急退出、文本输入和确认弹窗，然后按焦点查找动作。仅导航和输入允许重复按键，释放事件忽略。重载成功后换用整套新绑定。
5. `ui/widgets/chrome.rs` 按实际显示宽度排布主键和操作说明。可配置键位由动作注册表提供，翻译资源仅保存操作说明。固定的文本编辑和确认键独立处理。
6. 默认用 `PageUp` / `PageDown` 或 `Ctrl+Up` / `Ctrl+Down` 翻页。进程、服务、启动项、网络端点和登录会话列表按可见行数移动，性能页按指标分类移动。各焦点的完整映射见[按键手册](KEYBINDINGS.md)。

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
- 采样线程 panic 后将对应域标为 `Stopped`；
  录制写盘失败停止录制并报告，不拖垮主程序。

## 11. 国际化

实现方式见 5.9。补充约定：

- key 使用 ASCII 与点分层级，按页面/区域划分命名空间，
  例如 `tab.processes`、`tab.services`、`status.exited`。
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

下表列出主要入口。文中的 Rust 文件路径相对 [src/](../src/)，带 `src/` 或 `tests/` 前缀的路径相对仓库根目录。`tests/architecture.rs` 自动检查这些路径和文档内的相对链接。

| 目录 | 入口 |
|---|---|
| [src/](../src/) | `main.rs`、`lib.rs`、`cli.rs`、`i18n.rs`、`logging.rs` |
| [app/](../src/app/) | `app/run.rs`、`app/dispatch.rs`、`app/confirmation.rs`、`app/messages.rs`、`app/recording.rs`、`app/settings.rs`、`app/keymap.rs`、`app/tabs.rs` |
| [config/](../src/config/) | `config/mod.rs`、`default.toml`、`config/editor.rs`、`config/keys.rs`、`config/keys/chord.rs` |
| [query/](../src/query/) | `query/mod.rs`、`query/field.rs` |
| [core/](../src/core/) | `core/mod.rs`、`core/entry.rs`、`core/endpoint.rs`、`core/metrics.rs`、`core/process.rs`、`core/process_tree.rs` |
| [sources/](../src/sources/) | `sources/mod.rs`、`sources/change.rs`、`sysinfo/`、`linux/`、`windows/` |
| [collect/](../src/collect/) | `collect/sampler.rs`、`collect/worker.rs`、`collect/store.rs`、`collect/diff.rs`、`collect/history.rs` |
| [commands/](../src/commands/) | `commands/mod.rs`、`commands/executor.rs`、`commands/policy.rs` |
| [record/](../src/record/) | `record/mod.rs`、`record/recorder.rs`、`record/metrics.rs`、`record/format.rs`、`record/headless.rs` |
| [replay/](../src/replay/) | `replay/mod.rs`、`replay/reader.rs`、`replay/analysis.rs`、`replay/view.rs` |
| [ui/](../src/ui/) | `ui/mod.rs`、`ui/layout.rs`、`ui/theme.rs`、`ui/text.rs`、[pages/](../src/ui/pages/)、[widgets/](../src/ui/widgets/) |
| [events/](../src/events/)、[terminal/](../src/terminal/) | `events/mod.rs`、`terminal/mod.rs` |
| [common/](../src/common/) | `common/mod.rs`、`common/local_time.rs` |
| [locales/](../src/locales/) | `en-US.toml`、`zh-CN.toml` |

## 14. 扩展指南

### 新增查询字段

`query/mod.rs` 按 `Accessor` 类型提供匹配规则，`query/field.rs` 定义字段类型、单位、取值和比较规则。各数据模型在自己的模块里实现 `Searchable`，同一模型在不同平台上共用字段声明。

| 数据行 | 字段声明 | 仅限显式查询的字段 |
|---|---|---|
| 进程 | `core/process.rs` 的 `process_fields!` 生成 `ProcessField` 和字段表 | `@named` 后的 `ppid` |
| 服务、启动项、用户 | `core/entry.rs` 的 `impl Searchable for Entry` | 无 |
| 网络 | `core/endpoint.rs` 的 `impl Searchable for EndpointRow` | `NAMED_ONLY` 中的 `ip`、`port` |

普通关键词搜索 `FIELDS` 里的文本和标识符，只允许按字段名查询的值放进 `NAMED_ONLY`。多个取值函数使用同一个字段名时，任意一个匹配即可。`Query::<Entry>::new` 使用稳定状态名和系统原文，不依赖当前语言；`ui/widgets/entry_list.rs` 通过 `Query::with_text_alias` 为 `Entry::STATUS` 提供本地化标签，切换语言时重新匹配已有查询。

进程字段在 `process_fields!` 中声明字段标识、查询名称和取值函数。表格列在 `ui/pages/processes/tree.rs` 的 `COLUMNS` 中引用字段，指定标题、列宽和最小显示宽度；列按最小显示宽度递增排列，取值、单位和排序由 `ProcessField` 提供，与列顺序无关。`ui/widgets/filter.rs` 保存草稿和原文，提交时编译一次查询；空查询匹配所有行。

启用 `query` 特性后，Rust 调用方通过 `Query::new` 构造单个条件，用 `Query::all` / `Query::any` 组合，所有列表域支持 `DomainView::query`。网络端点用 `sample_endpoints()` 同步采样，再用 `Endpoint::into_rows` 按持有者展开为 `EndpointRow` 后匹配 `Query<EndpointRow>`；没有已知持有者的套接字仍产生一行，同一行的 PID 与进程名来自同一持有者。

### 新增数据源

1. 在 `core/` 定义或复用模型。条目型数据可参考 `core/entry.rs` 的 `Entry`。需要支持过滤的行在模型旁实现 `Searchable`。
2. 在 `sources/mod.rs` 定义接口并接入平台实现。性能采样可参考 `sources/sysinfo/performance.rs` 的接口和构造函数。
3. 在 `collect/store.rs` 扩展 `Snapshot`、`view` 和 `update_frame`。需要历史时在 `collect/history.rs` 实现 `Project`，需要差分时检查 `collect/diff.rs`。
4. 在 `config/default.toml` 添加间隔，在 `common/mod.rs` 的 `sampling_intervals!` 中绑定采样类型和配置键。在 `collect/sampler.rs` 指定所属域，以 `Schedule::worker` 注册线程。启动和热更新按类型读取间隔。
5. 验证首次采样、成功空值、失败后保留旧值和恢复。按需接入页面、录制与回放。

### 新增页签

1. 在 `core/mod.rs` 扩展 `Domain`。需要新数据时按上节接入，复用数据时也要检查帧读取与采样调度。
2. 参照 [服务页](../src/ui/pages/services/) 建立页面模块，按 `ui/pages/page.rs` 实现 `Page`。在 `ui/pages/mod.rs` 声明模块，并在 `register_pages!` 中按显示顺序注册域、页面字段、类型和长短标题键。
3. 在两份语言文件中添加文案。页面分发、前后切页、页签标题和鼠标命中共用注册声明。
4. 复用已有动作与焦点。新增键位时同步检查 `PageAction`、`config/keys.rs`、`config/default.toml` 和 `app/keymap.rs`。
5. 写操作通过 `PageIntent` 表达。检查 `app/confirmation.rs` 的目标固定、`commands/mod.rs` 的请求与结果、`commands/executor.rs` 的执行和刷新域。
6. 在 `ui/pages/tests.rs` 与 `app/dispatch/tests.rs` 验证渲染、双向切页、过滤与确认。

### 新增平台（例如 macOS）

1. 确认 sysinfo 在目标平台可用的指标和权限要求。
2. 在 `sources/` 下新增 `macos/`，实现进程身份核验与控制、服务、启动项、登录会话等原生部分。
3. 在 `sources/mod.rs` 接入新平台模块，并按 §3 检查默认目录、本地时间、信号与功能开关。
4. 在 `Cargo.toml` 增加 `[target.'cfg(target_os = "macos")'.dependencies]`。
5. 若某项能力不可用，返回 `Unsupported`，并验证该平台的降级行为。

### 新增语言

1. 在 `src/locales/` 新增 `<tag>.toml`。
2. 在 `i18n.rs` 增加标签解析，更新 `config/mod.rs` 的可选语言和 `app/run.rs` 的切换逻辑。
3. 在配置与命令行文档中补充可选值。
4. 更新 key 集合一致性测试。

### 扩展录制字段

1. 在 `record/metrics.rs` 声明数值指标的 JSON 字段、单位、适用范围和取值表达式。录制与回放共用声明。身份和拓扑字段在 `record/format.rs` 显式写入。
2. 如语义不兼容，提升 `schema` 版本并记录迁移说明。
3. 更新录制测试与文档示例。

### 插件边界

本版本不支持运行时插件。保留的扩展点是
`sources` 的 trait、`Page` trait、`Request` 通道与 `record` 的格式层。
不要在 `core`/`ui` 中泄漏 sysinfo 或平台具体类型；
未来若做插件，再在这些边界上增加注册机制。

## 15. 测试策略

变更应覆盖相关单元测试、集成测试和适用的验收场景，并至少运行一次 Windows 目标检查。
涉及 Windows 原生接口时，还需在实机验证窗口、会话和权限边界。

### 现有覆盖与验证边界

- [集成测试](../tests/) 覆盖日志初始化与优先级（`tests/diagnostics.rs`）、复合查询（`tests/query.rs`，启用 `query` 特性）、无终端录制和进程指标（`tests/recording.rs`）、回放与导出（`tests/replay.rs`）。
- `collect/worker.rs` 用固定系统源验证录制视图和页面历史的一致性，并注入会 panic 的进程源验证故障隔离。`sources/change.rs` 用假服务和启动项源验证写操作。
- `app/dispatch/tests.rs` 注入假进程源与控制器，让采样线程、Store、页面、确认流程和执行器共同处理同秒 PID 复用，验证旧目标被跳过。
- `collect/store.rs` 的测试可指定发布时间和读取时刻，覆盖系统时间回拨、窗口边界和同一时间戳下的多次发布。线程调度与录制仍使用真实时钟。
- [fixtures/](../tests/fixtures/) 有 `systemctl.txt` 和 `demo.desktop`。Linux 会话测试在 `sources/linux/session.rs` 按本机 `libc::utmpx` 布局构造登录记录和截断输入。
- **Windows 实机验证边界**：Linux 上可运行 Windows 存储缓冲区解析测试。Windows 目标的交叉检查只检查编译。Windows CI 运行 `sources/tests.rs` 的只读测试，检查 SCM 服务状态与操作方向、WTS 会话只读性和系统卷关联。无登录用户或无法读取存储布局时只能验证降级路径。实际服务启停、多用户会话、不同驱动的 Storage IOCTL 和权限差异需在 Windows 上单独验收。没有相应实机记录时，按未经实机验证处理。

### 变更验收清单

以下是按改动选择的验收场景，部分需要手动执行。

- **行为测试**：
  - 绘制 A 后发布 B 并改变排序，输入仍绑定 A 的目标。确认期间复用 PID，即使启动秒相同也不得操作新实例。
  - 父进程晚于子进程时断开父子关系。树操作包含原快照的折叠后代，不包含确认期间出现的新后代。
  - 应用分组覆盖同名不同路径、多个窗口、跨用户、跨会话、父进程退出和 PID 复用。
    每个实例只计一次，组行不能作为结束或录制目标。清空搜索后恢复折叠状态。
  - 刷新成功即使内容相同也更换数据句柄。失败保留旧值和两个时间，不追加历史，恢复后清除提示。
    交错发布与读取时，帧内快照与历史保持同一发布进度。分别验证空列表、无权限与平台不支持。
  - 配置文件损坏时启动只读，重载失败保留原配置，命令行只读始终有效。
    只读切换拒绝未开始的目标。采样线程 panic 或结果通道满时退出仍恢复终端。
  - Headless 显式 `--interval 100ms` 时写入间隔为 100ms，系统采样钳制到 250ms。
    TUI 录制期间性能与进程域使用配置间隔，重载后的间隔变化写入样本。
  - 逐行解析 §5.4 示例，验证 header 的域间隔、两个网络样本共享 `source_t`、
    第二个进程值为空且 `dropped` 为零。模拟错过一次写入，验证 `dropped` 加一。
  - 回放覆盖仅系统、附加进程、目标退出、重复采样时间、时钟回拨、缺少 footer 和损坏尾行。
    核对区间统计、相对时间对齐与 CSV 缺值，确保历史 PID 无法触发实时操作。
- **渲染测试**：
  - 使用 ratatui 的 `TestBackend`，对固定输入断言输出缓冲。
  - 中英文两种 locale 各渲染一次关键页面。
- **新增样本**：优先使用脱敏文件或按目标平台布局生成的合成记录。
- **基准测试**：
  - 万级进程的排序与过滤。
  - 一帧渲染耗时。
  - 历史追加、图表取点与大量序列下 `update_frame` 的持锁时间。

[benches/](../benches/) 下的三个 Criterion 基准目标使用 `bench` 特性和合成数据。Criterion 仅作为开发依赖。

```sh
cargo bench --features bench
cargo bench --features bench --bench processes
cargo bench --features bench --bench performance
cargo bench --features bench --bench store
```

Criterion 自动预热、采样并与本机上次结果比较，默认 HTML 报告位于 `target/criterion/report/index.html`。
`cargo test --all-targets --all-features` 运行查询集成测试并以测试模式检查各基准，无需完整计时。默认构建跳过需要特性的目标。
Criterion 的间接依赖 `alloca` 包含 C 代码。交叉检查 `--all-targets` 时，需为目标平台配置 C 编译器和归档工具。

进程页使用 120×40 的测试终端，包含移动选择和绘制，不含真实终端 I/O。
历史基准在 256 个逻辑核心、1000 个历史点下测量发布和增量取帧。取帧时间包含读锁获取与释放，可作为无竞争时持锁耗时的上界。
图表基准单独测量从整机 CPU 历史中提取 1000 个曲线点的耗时。耗时用于同机比较，不设 CI 时间阈值。

## 16. 性能考虑

- 各采样组独立执行系统读取，在更新计划与发布数据时短暂竞争 Store 写锁。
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
