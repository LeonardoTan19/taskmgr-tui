# taskmgr-tui 架构设计

当前在一个 crate 内分离采样、交互、录制和系统写操作。第 1 至 13 节描述现有实现，[扩展设计](#14-扩展设计)说明后续功能如何接入。

## 1. 运行模式

[入口](../src/lib.rs)负责配置、语言和日志初始化，然后按模式启动所需组件。

- **实时界面**由 [app](../src/app/run.rs) 协调采样、绘制和系统操作，可随时启动录制。
- **无界面录制**复用采样器和录制器，无需终端或命令执行器。
- **离线回放**只读取录制文件。摘要与 CSV 导出在初始化终端前完成，交互回放单独启动终端。历史 PID 无法触发实时操作。

## 2. 数据流

```text
sources ──> collect ──> Store ──> update_frame ──> app ──> UI
                          └──> view ──> Recorder ──> JSONL

UI ──> PageIntent ──> app ──> commands ──> sources（写操作）
                       ▲          │
                       └─ 结果 ───┘
```

采样、写操作和录制各自在独立线程运行。主循环读取最新快照，处理输入和命令结果。
终端轮询超时只唤醒主循环，采样频率与重绘频率彼此独立。

## 3. 分层与依赖

上图描述运行时数据流。下表从左向右读，列出各模块在生产代码中允许直接引用的项目内模块。
第三方库和测试辅助代码不在表内。模块之间禁止循环依赖。

| 层与模块 | 允许直接依赖 |
|---|---|
| 入口 `lib.rs` | 所有层，负责组装和启动 |
| 应用 `app` | `cli`、`config`、`logging`、`events`、`ui`、`collect`、`commands`、`record`、`core`、`query`、`i18n`、`common` |
| 命令行 `cli` | `config`、`sources`、`record`、`replay`、`i18n`、`common` |
| 渲染 `ui` | `collect`（只读视图）、`config`、`core`、`query`、`i18n`、`common` |
| 回放 `replay` | `record`（格式与指标定义）、`i18n` |
| 录制 `record` | `collect`、`config`、`core`、`i18n`、`common` |
| 采样 `collect` | `sources`、`core`、`query`、`common` |
| 命令 `commands` | `sources`、`core`、`common` |
| 数据源 `sources` | `core`、`common` |
| 领域模型 `core` | `query::field`、`common` |
| 日志 `logging` | `config`、`i18n` |
| 配置 `config`、国际化 `i18n` | 各自只依赖 `common` |
| 查询 `query`、通用工具 `common`、输入 `events`、终端 `terminal` | 无 |

### 关键边界

- `events` 只返回终端输入和轮询结果。由 `app` 结合焦点解释按键，避免输入层反向依赖应用状态。
- `ui` 不依赖 `app`、`sources`、`commands` 或 `record`。页面通过 `PageIntent` 表达操作意图，
  由 `app` 统一处理确认、权限和录制控制。
- `collect` 与 `commands` 互不依赖。命令完成后，只有 `app` 负责根据结果请求刷新。
- `record` 不依赖 `ui`，无界面录制可独立运行。`replay` 只复用录制格式和指标定义，不接入实时采样或命令执行器。

### 平台边界

[core](../src/core/) 定义跨平台模型。[sources](../src/sources/) 封装系统接口、
平台数据解析和操作目标核验。采样线程与命令执行器分别创建数据源，互不共享可变状态。
平台特有的句柄和第三方采集库类型留在适配器内。

[Linux](../src/sources/linux/mod.rs) 和 [Windows](../src/sources/windows/mod.rs)
分别实现进程和性能采样，按需组合 `sysinfo` 与原生接口。
两个平台共享 `sources/process.rs` 中的用户缓存、CPU 和 I/O 采样基线，
以及 `sources/performance.rs` 和 `sources/storage.rs` 中的数据转换和分区间隙计算。

## 4. 采样调度

[采样器](../src/collect/sampler.rs)为每个刷新组安排独立线程，慢速进程枚举不会阻塞 CPU 曲线。
除按需采样项外，进程和性能数据在前台按配置间隔采样，录制期间保持该频率，其余时间间隔乘以 `intervals.background_multiplier`（默认 2）。进程页和性能页共用系统、磁盘和网络采样线程，分别按各自的配置间隔更新。进程页只读取最新快照与状态，跳过性能历史。

Linux 从 `/proc/diskstats` 中的设备忙碌毫秒数计算活动率，从 sysfs 读取网卡链路速率与双工模式。Windows 从 `DISK_PERFORMANCE` 计算 `1 − ΔIdleTime / ΔQueryTime`，通过 `GetIfEntry2Ex` 获取在线硬件网卡的接收、发送链路速率，并按接口 GUID 查询 [NDIS 链路状态](https://learn.microsoft.com/en-us/windows-hardware/drivers/network/oid-gen-link-state)中的双工模式。Linux 按接口索引和 MAC 地址缓存链路参数，Windows 按 GUID 缓存双工模式，速率发生变化时重新查询。两端缓存最长 5 秒。

系统信息与单网卡曲线共用同一份链路参数。利用率先按方向用实际比特率除以相应的协商速率。半双工取两项之和，全双工取较高值。双工未知时按较高值估算，缺少速率时不显示占比。链路参数变化后，等到连续两次读数一致才显示占比。

`[intervals]` 中的 `services` 和 `startup` 独立配置。普通时长沿用前台定时、后台乘以倍率的规则。`on_demand:时长` 仅在页面打开时按指定周期刷新。`on_demand` 只响应进入页面、手动刷新和操作结果。默认值见[配置文件](../src/config/default.toml)。离开页面后收到服务或启动项操作结果时，单次刷新对应数据，随后继续暂停。暂停期间保留缓存和上次成功时间。

`gpus` 默认按 `1s` 定时采样，也接受 `on_demand:时长`。GPU 利用率需要连续读数，因此单独的 `on_demand` 无效。查看性能页（含系统信息）或录制时按指定周期采样，全部离开后按需模式暂停。恢复后的首个样本保留显存读数，利用率留空，下一次采样才计算利用率。录制头使用配置周期，录制时切页不会额外触发 GPU 采样。

### 进程与连接

进程列表在前台时由进程线程批量读取磁盘和 TCP 计数，按实例独立差分。Linux 读取 `/proc/<pid>/io`，Windows 读取 `SystemFullProcessInformation` 的磁盘计数。每轮按地址族共享 TCP 连接表，采样后复核进程实例。列表速率与详情、录制分别维护基线。

[完整进程详情](../src/ui/pages/processes/inspector.rs)按 PID 和原生实例标识订阅。详情与列表共用磁盘计数来源，分别维护差分基线。读取失败时详情显示原因，恢复后的第一次成功采样只建立基线。录制独立沿用 sysinfo 进程 I/O 计数，Windows 可能包含非磁盘操作。只有交互查看读取工作目录与命令行，这两个字段不会写入录制。页面按采样时间去重，最多保留 `history.points` 个数值样本。
[端点线程](../src/collect/endpoints.rs)仅在网络页或进程详情的连接栏采样。对实例订阅，在枚举前后核对实例，发布前复核目标和订阅版本。网络页为每个可见持有者保留一行，归属未知的端点也保留一行。详情只接收该实例的端点。
[进程流量线程](../src/collect/traffic.rs)仅在完整详情持有已核验的进程标识时运行，沿用网络采样间隔。采样前后复核原生实例标识。Linux 按目标进程的文件描述符匹配 SOCK_DIAG，按套接字 cookie 跟踪 TCP_INFO 计数器。Windows 按本地地址、远端地址和连接创建时间匹配，仅读取已有的 TCP EStats。先逐连接计算收发增量，再按单调时钟的实际间隔换算速率。

列表和详情只合计两次均可见的 TCP 连接。两次均为空时速率为零，有连接但无交集时留空，只有部分匹配时标记 `~`。Linux 批量采样按进程去重文件描述符，多个进程共享套接字时各自计入完整增量，列表以 `~` 提示归属重叠。详情只扫描目标进程。应用组继承成员的标记，整机负载独立取自设备采样。关闭详情、切换实例、采集失败、计数回退或采样间隔过长都会使旧基线失效。

### 系统信息与刷新

性能页的[系统信息视图](../src/ui/pages/system.rs)复用性能采样线程。首次进入和手动刷新时，系统线程按请求读取 [MachineInfo](../src/sources/performance.rs)，缓存系统版本、虚拟化环境、CPU 拓扑和运行时间基准。页面按单调时钟推算运行时间。切页保留缓存，静态字段不写入曲线历史。

切页、手动刷新和命令完成都可以请求刷新。[工作线程](../src/collect/worker.rs)合并唤醒请求，
更新周期时保留数据源和差分基线。[磁盘和网络速率](../src/collect/diff.rs)按设备匹配，
用累计字节差除以实际经过时间。首次采样、计数回退、设备重现或失败后恢复时，速率留空。

## 5. 快照与历史

[Store](../src/collect/store.rs) 按域保存最新值。生产者在锁外构造不可变数据和历史点，
在同一次短写锁内发布数据、时间、状态和历史。各域独立采样，同一帧内的采样时间可以不同。

| 采样结果 | 状态 | 数据和成功时间 | 性能历史 |
|---|---|---|---|
| 尚未采样 | `Pending` | 空 | 不追加 |
| 成功，包括空列表 | `Ready` | 发布新 `Arc`，更新时间 | 追加 |
| 采集失败 | `Failed(kind)` | 保留上次成功值 | 不追加 |
| 线程异常退出 | `Stopped` | 保留上次成功值 | 不追加 |

单项指标缺失时域仍可为 `Ready`。界面区分缺值与零，失败时显示原因和旧数据的年龄。

- `update_frame` 在同一次读锁内取得页面快照和可见历史。未变化的域复用上帧数据，
  页面用 `Arc::ptr_eq` 判断排序缓存是否有效。
- 系统信息视图只取静态缓存及系统、磁盘、网卡、GPU 的最新值。曲线视图按时间窗口取历史。两个视图共用[存储分组](../src/ui/pages/storage.rs)，各自维护展开状态。折叠不改变采样、[设备汇总](../src/core/metrics.rs)或录制内容。
- `view` 只取录制需要的系统、磁盘、网卡、GPU 和进程最新值，不包含端点等其他域。绘制与写盘都在释放读锁后进行。
- [历史点](../src/collect/history.rs)由生产者写入有界环形缓冲。图表按单调时间对齐，
  性能页在相邻有效采样列之间做线性插值，等待新样本时沿用最新值。缺失读数会中断插值，采样失败或停止时不再向右延伸旧值。这些处理仅影响绘图，不向历史写入额外样本。绝对时间用于录制文件中的时间戳。

## 6. 页面与输入

[页面](../src/ui/pages/)通过 `PageCtx` 读取帧，维护数据、过滤条件和选中项身份。页面不持有 Store，也不直接调用系统接口。

[页面注册表](../src/ui/pages/mod.rs)生成主导航顺序 `Tab::ORDER`，设置排在末尾。按键、页签点击和滚轮通过 `Action::Select` 切页。打开设置时保留当前采集域和[导航历史](../src/ui/pages/router.rs)。系统信息与性能曲线共用导航项，各自保留页面状态和历史入口。访问历史仅保存页签标识，最多可后退 64 步。
进程与网络的关联跳转临时替换目标页，返回时恢复原页面及其过滤条件。路由切换后，旧页面的点击区域立即失效。

网络页与进程详情连接栏共用 [EndpointRow 列定义](../src/ui/widgets/entry_list/endpoint.rs)和 [EntryList 表格](../src/ui/widgets/entry_list.rs)，分别维护排序、选择和滚动位置。连接栏只消费[端点线程](#4-采样调度)核验过的实例快照。

[布局](../src/ui/layout.rs)为性能页和设置页分配 18 至 32 列的侧栏，至少保留 44 列显示详情。
空间不足时，性能页改用上下布局，设置页隐藏侧栏。
[输入文本](../src/ui/widgets/editor.rs)按字素宽度截断，保留正在编辑的末尾。
[浮层面板](../src/ui/widgets/panel.rs)在绘制帮助和确认弹窗前清理跨边界的宽字符。

[主题](../src/ui/theme/mod.rs)集中定义选中行、焦点样式和选中标记，具体颜色由[调色板](../src/ui/theme/palette.rs)提供。
[布局](../src/ui/layout.rs)统一计算侧栏和紧凑页签的切换条件。[导航](../src/ui/widgets/tabs.rs)共用绘制和点击区域。[快捷键组件](../src/ui/widgets/shortcuts.rs)从当前可用操作生成标题栏、底栏和帮助菜单，所有入口使用同一套按键绑定。
[确认弹窗](../src/ui/widgets/modal.rs)负责展示操作目标和确认按钮。

性能页负责选取指标和缓存历史数据，[指标卡片](../src/ui/widgets/metric_card.rs)绘制摘要与时间曲线，返回下一列的刷新时间。
进程详情将[字段生成](../src/ui/pages/processes/inspector/fields.rs)与[布局和折行](../src/ui/pages/processes/inspector/view.rs)分开。
[迷你曲线](../src/ui/widgets/sparkline.rs)用空格表示缺失的样本，用中点表示零值。

[表格组件](../src/ui/widgets/data_table.rs)统一绘制表头和选中行，处理列焦点、排序方向、翻页和滚动。
进程表的整机汇总复用扣除滚动条后的列宽和点击区域。先绘制选中行样式，再叠加 CPU、内存、磁盘和网络单元格的资源底色。
每张表按字段保存排序，列的位置随窗口宽度变化。普通列表排序可见行的索引，进程树只在同级节点间排序。

[输入路由](../src/ui/pages/pointer.rs)从[页面输入状态](../src/ui/widgets/input.rs)读取焦点与可操作区域。
悬停和左键点击共用最近一帧的布局。悬停只更新样式，编辑和确认弹窗会屏蔽背景表格。
[应用层](../src/app/dispatch.rs)管理弹窗和录制状态，后台刷新不会改变待确认的操作目标。

## 7. 系统写操作

1. 页面提交 `PageIntent`。[确认逻辑](../src/app/confirmation.rs)从已显示帧固定目标。
   通过鼠标或帮助菜单发起的写操作始终确认，直接按快捷键时遵循 `confirm_dangerous`。取消或成功重载配置会清除待确认目标。
2. 应用层检查只读策略，再向[执行器](../src/commands/executor.rs)的有界队列提交请求。
   队列满时立即反馈。执行器串行处理，逐目标复查写权限。切换为只读使旧请求的权限版本失效，
   即使恢复可写，尚未开始的旧目标仍会取消。
3. 平台层执行操作，观察到目标状态变化才报告成功。每条已接收请求都返回最终结果，
   包括取消和超时。应用层据此刷新受影响的域。

**进程身份必须在采样时固定。** PID 可能复用。执行时用稳定句柄核验原生实例标识，
验证、操作和等待都引用同一实例。已退出或身份不符时跳过，无法可靠核验时拒绝操作。
禁止仅凭 PID 执行，也不能在确认后补取原始标识。

## 8. 查询

[查询引擎](../src/query/)定义字段类型、单位和匹配规则。各行模型在 `core` 中实现 `Searchable`，
区分普通搜索字段与仅供显式查询的字段。用 `Searchable::fields()` 枚举字段，或用 `Searchable::field(name)` 按名称或别名查找。
`Field::new(name, accessor)` 从取值函数推导 `unit()` 和 `operators()`，可链式调用 `aliases`、`candidates` 和 `also` 声明别名、候选值和第二个同类型取值函数。
查询、校验、高亮和补全共用这些定义。启动项和服务共用行类型，服务页用 `Entry::SERVICE_FIELDS` 指定可提示的字段和状态值。界面可添加本地化状态文本，底层查询使用稳定值。
网络端点按持有者展开，确保同一行的 PID 和进程名来自同一实例。语法见[查询说明](QUERY.md)。

Cargo 的 `query` 特性通过[库入口](../src/lib.rs)导出查询模块、部分领域类型、快照和端点采集函数，供 Rust 调用方使用。[命令行](../src/cli.rs)目前只有 `record` 和 `replay` 两个子命令。

## 9. 配置

命令行参数优先于配置文件，缺省值来自编译时嵌入的[默认配置](../src/config/default.toml)。
Linux 默认读取 `~/.config/taskmgr-tui/config.toml`，Windows 默认读取 `%APPDATA%\taskmgr-tui\config.toml`。

### 9.1 加载与重载

[设置页](../src/ui/pages/settings/state.rs)按界面分类组织字段，读写沿用原配置路径。
[设置编辑器](../src/config/editor.rs)从默认表生成编辑项。打开设置页时提示是否删除未识别的键，保留时原样写回。[配置解析](../src/config/mod.rs)负责校验，
[应用层](../src/app/settings.rs)负责保存并重载配置。设置页只提交编辑意图，保存失败保留草稿。重载失败保留原配置。成功时更新采样计划、
历史窗口、界面、键位、安全策略和日志级别。日志目录与保留天数在重启后生效。

### 9.2 键位系统

[动作注册表](../src/config/keys.rs)关联配置路径、适用焦点、提示和长按规则。
配置与终端输入使用相同的按键表示，只有焦点重叠的绑定才会冲突。
[键盘映射](../src/app/keymap.rs)优先处理紧急退出。键盘和鼠标共用[输入层](../src/ui/pages/mod.rs)，依次检查确认弹窗、设置、过滤编辑、帮助菜单和当前页面。页面再按表头、列表或进程详情等焦点分发动作。
[帮助菜单](../src/ui/pages/help.rs)与底栏共用当前页操作列表。菜单内按回车与鼠标点击共用确认流程。
默认映射和配置示例见[按键手册](KEYBINDINGS.md)。

## 10. 国际化

[语言注册表](../src/common/locales.rs)统一提供配置、CLI 和设置页使用的语言列表。
使用 Python 3.11 及以上版本运行[语言包脚本](../scripts/i18n.py)。例如新增法语时执行
`python3 scripts/i18n.py --new fr-FR Français`。脚本把标签和原生名称追加到注册表，
并在[翻译目录](../src/locales/)生成 `fr-FR.toml`，已有文件不会被覆盖。
模板复制英文文案，每条上方都有 `# TODO: translate`。翻译时保留占位符和排版空格，逐项移除标记。
新语言会立即出现在语言选项中，提交前请确认所有标记都已处理。

翻译按使用场景分表。新增文案时，先找所属页面或功能，多个页面含义一致的文案放到共享分区。
每条译文写在一行内，保留用于界面排版的首尾空格。

| 使用场景 | 分区示例 |
|---|---|
| 全局提示、页签、通用快捷键提示 | `[app]`、`[tabs]`、`[actions]` |
| 跨页面的表格、过滤、确认框 | `[table.columns]`、`[filter]`、`[confirmation]` |
| 页面专用列名、快捷键提示和条目状态 | `[network.columns]`、`[services.actions]`、`[startup.state]` |
| 结束进程前的确认、执行结果 | `[processes.confirmation]`、`[processes.termination]` |
| 性能页的各类指标 | `[performance.cpu]`、`[performance.disk]`、`[performance.memory]` |
| 采样、数据源错误、命令提交和执行 | `[sampling]`、`[source_errors]`、`[commands]`、`[commands.change]` |
| 命令行帮助、录制和回放界面 | `[cli.record]`、`[cli.replay]`、`[recording]`、`[replay]` |
| 配置加载、设置页编辑、快捷键绑定 | `[config]`、`[settings]`、`[settings.shortcuts]` |

设置页按配置路径动态查找译文。分类标题放在 `[settings.groups]`，例如 `"keybindings.processes"`。
字段名放在 `[settings.fields.<配置表路径>]`，例如 `[settings.fields.keybindings.processes]` 下的 `kill_tree`。
配置告警键也会写入诊断日志，修改时要检查日志兼容性。

修改后运行 `python3 scripts/i18n.py`，按表名和表内键名字典序排列所有语言包。
独立注释随下一行一起移动。CI 用 `--check` 检查排序、跨语言分区和键名一致性，以及未使用键。

单独运行 `python3 scripts/i18n.py --unused` 可列出疑似未使用的键，发现问题时返回非零状态，不删除文案。
脚本扫描 `src` 下 Rust 代码中的完整字符串字面量，跳过注释和常见的测试代码，再根据默认配置推导设置页分组和字段。
普通字符串与翻译键同名可能导致漏报。新增动态拼接规则时，请同步更新脚本和测试。
运行 `cargo test --locked --lib i18n::tests` 可检查占位符、配置路径和编译后的翻译结果。

CLI 帮助与运行时共用语言优先级。先看 `--lang`，再看 `ui.language`。
选择 `auto` 时依次检查 `LC_ALL`、`LC_MESSAGES`、`LANG`，无法匹配时回退到默认语言。
只有 [i18n](../src/i18n.rs) 访问 rust-i18n 内部函数。界面在绘制时翻译，切换语言后立即生效。

## 11. 录制

[录制器](../src/record/recorder.rs)按固定写入周期读取 Store。写入快于采样时会重复读取同一点，
慢于采样时可能漏掉中间峰值。错过写入时刻就跳过，只有错过的计划写入才计入 `dropped`。

TUI 从已显示帧绑定进程，无界面模式从首次成功采样中选择。整个会话只跟踪原实例，
退出后继续录制系统指标。文件可能包含 PID、进程名和可执行文件路径。

### JSONL v2

录制与回放只支持 `schema: 2`。每个 UTF-8 文本行是一个完整 JSON 对象。
[格式定义](../src/record/format.rs)负责身份和拓扑字段，录制与回放共用[指标及单位](../src/record/metrics.rs)。

- **header** 列出启用域、目标、写入周期 `interval_ms` 和各域实际配置的采样周期
  `sampling_intervals_ms`。周期变化后，首次读到变化的 sample 写入完整的新周期表，沿用至下次变化。
- **sample** 的 `seq` 从 1 连续编号。`t` 是读取 Store 的时间，`source_t` 是各域最近成功采样的时间。
  绝对时间均为 UTC epoch 毫秒。域状态与快照一致，失败或停止时保留旧值和原时间。
  从未成功时数据与时间为 `null`，缺失指标为 `null`，成功的空列表为 `items: []`。
- **footer** 记录成功写入数、错过的写入数和按单调时钟计算的时长。异常中断时可能缺失。

下例中两次写入共享同一个网络采样点。第二次进程采样成功，确认原实例已退出，
因此 `process_meta.state` 为 `ready`，而 `process` 为 `null`。

```jsonl
{"kind":"header","schema":2,"app":"taskmgr-tui 0.1.0","started_at":1790000000000,"interval_ms":1000,"sampling_intervals_ms":{"networks":2000,"process":1000},"os":"linux","arch":"x86_64","domains":["networks","process"],"target":{"pid":1234,"start_time":1789999900000,"name":"game","exe":"/opt/game"}}
{"kind":"sample","seq":1,"t":1790000001000,"networks":{"state":"ready","source_t":1790000000900,"items":[{"id":"eth0","rx_bps":1000000,"tx_bps":200000}]},"process_meta":{"state":"ready","source_t":1790000000950},"process":{"pid":1234,"start_time":1789999900000,"name":"game","exe":"/opt/game","cpu":25.0,"memory":2147483648,"virtual_memory":8589934592,"read_bps":4096,"write_bps":8192}}
{"kind":"sample","seq":2,"t":1790000002000,"networks":{"state":"ready","source_t":1790000000900,"items":[{"id":"eth0","rx_bps":1000000,"tx_bps":200000}]},"process_meta":{"state":"ready","source_t":1790000001950},"process":null}
{"kind":"footer","ended_at":1790000002100,"samples":2,"duration_ms":2100,"dropped":0}
```

## 12. 回放

[读取器](../src/replay/reader.rs)按文件顺序建立稀疏索引，用相邻写入时间的非负差值构造相对时间轴。
损坏行可跳过，缺少 footer 时无法核实丢弃数。[区间统计](../src/replay/analysis.rs)按域去除连续重复的
`source_t`，CSV 保留每次写入。操作和异常提示见[回放说明](REPLAY.md)。

## 13. 故障与退出

主循环检查采样线程是否异常退出，跨页提示故障。退出时取消排队的命令，在限定时间内收齐执行结果，超时报告错误。随后停止采样器，
释放录制状态并[恢复终端](../src/terminal/)。[日志](../src/logging.rs)在后台写入，
对重复采样错误限频。日志不得记录命令行原文、密钥或环境变量。

## 14. 扩展设计

以下接口面向[后续扩展](ROADMAP.md#后续扩展)，尚未实现。

### 只读监视接口

先在现有模块内验证以下接口，再提取独立监视库。

- **采样与订阅。** 调用方指定采样域、间隔和历史窗口，单次查询另设等待上限。由 `collect` 管理工作线程、差分基线和取消订阅。对外返回带采样时间和状态的只读快照，`Store` 的发布接口留在内部。页面焦点和录制开关由调用方转换为采样需求。
- **平台读写分离。** 当前 [sources](../src/sources/mod.rs) 同时提供枚举与控制能力。拆库时将进程、服务和启动项的读取接口与变更接口分开。监视库包含只读数据源、领域模型、采样、历史和查询。确认、权限复查、命令执行和平台写操作留在应用侧，沿用[目标核验](#7-系统写操作)。
- **跨域关联。** 服务通过可核验的进程实例关联，汇总时按实例去重。无法确认归属的进程单独标记。

### 接入方式

| 调用方 | 职责与约束 |
|---|---|
| 实时界面 | `app` 管理订阅生命周期，`ui` 消费快照。新增页面使用 [Page](../src/ui/pages/mod.rs) 和现有输入路由 |
| CLI 查询 | 入口在初始化终端前执行只读查询，不启动命令执行器。按请求取域，速率等待有效差分。复用查询字段和匹配规则，输出层负责稳定的 JSON、退出码及超时提示 |
| 录制器 | 按独立写入周期消费快照。文件格式、指标编码和兼容性由 `record` 维护。CLI 查询 JSON 与 [JSONL v2](#jsonl-v2) 分别演进 |
| 录制管理页 | 页面只提交意图。应用层调度后台文件扫描和摘要读取，复用回放读取器。导出不覆盖已有文件。删除前确认路径并复核文件身份，只读或无法排除写入时拒绝删除 |

拆库前用同一组快照核对 TUI 与 CLI 的过滤结果，用无终端 Rust 示例验证单次查询、持续订阅和取消，再用现有录制样本验证回放与导出兼容性。

## 15. 测试策略

变更应运行相关单元测试、[集成测试](../tests/)和 Windows 目标编译检查。
`cargo test --all-targets --all-features` 包含查询集成测试和基准的测试模式。

- 采样与存储覆盖首次缺值、成功空值、失败恢复、线程退出和历史窗口边界。
- 页面与写操作覆盖显示帧和最新帧不一致、确认期间 PID 复用、只读切换和取消。
- 录制与回放覆盖重复采样点、目标退出、缺失尾行和时钟回拨。上面的 JSONL 示例由格式测试直接读取。
- Windows 交叉编译只能验证构建。原生窗口、服务启停、存储驱动和权限边界需要实机验证。
