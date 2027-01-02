# taskmgr-tui 按键手册

下表列出实时监控的[默认按键](../src/config/default.toml)。配置字段省略了 `keybindings.` 前缀，改键见[设置页](#设置页)和[配置文件的按键设置](#配置文件的按键设置)。

## 目录

- [通用规则](#通用规则)
- [全局按键](#全局按键)
- [列表通用按键](#列表通用按键)
- [各页面按键详解](#各页面按键详解)
  - [进程页](#进程页)
  - [性能页](#性能页)
    - [系统信息](#系统信息)
  - [服务页](#服务页)
  - [启动项页](#启动项页)
  - [网络页](#网络页)
  - [历史页](#历史页)
  - [设置页](#设置页)
- [过滤编辑与确认弹窗](#过滤编辑与确认弹窗)
- [配置文件的按键设置](#配置文件的按键设置)
  - [配置文件与生效方式](#配置文件与生效方式)
  - [分组与字段](#分组与字段)
  - [按键字符串写法](#按键字符串写法)
  - [配置示例](#配置示例)
  - [冲突、交换与回退](#冲突交换与回退)
  - [提示与固定按键](#提示与固定按键)

## 通用规则

- `Ctrl+C` 始终优先。确认弹窗、设置、过滤编辑和帮助菜单会拦截背景页面的按键。
- 列表其他页面动作只在按下时触发一次。

## 全局按键

| 默认按键 | 动作 | 配置字段 |
|---|---|---|
| `Ctrl+C` | 随时退出，包括编辑和确认期间 | 固定 |
| `q` | 退出实时监控 | `global.quit` |
| `?` | 打开或关闭当前页的帮助菜单 | `global.help` |
| `Tab` / `Shift+Tab` | 下一页 / 上一页，按进程、性能、服务、启动项、网络、历史、设置循环 | `global.next_tab` / `global.prev_tab` |
| `Alt+←` / `Alt+→` | 后退 / 前进。关联跳转后先返回来源页，前进不会重开临时视图 | `global.history_back` / `global.history_forward` |
| `r` / `F5` | 刷新当前页 | `global.refresh` |
| `F3` | 打开[设置页](#设置页) | `global.settings` |
| `R` | 重载配置 | `global.reload` |

帮助菜单中用 `↑` / `↓` 选择，`PgUp` / `PgDn` 翻页，`Home` / `End` 跳到首项或末项，`Enter` 执行，`Esc` 关闭。通过菜单执行系统变更始终需要确认。

## 列表通用按键

| 默认按键 | 动作 | 配置字段 |
|---|---|---|
| `↑` / `k` | 上移一行，在数据表首行再按一次聚焦表头第一列 | `list.up` |
| `↓` / `j` | 下移一行 | `list.down` |
| `PgUp` / `Ctrl+↑` | 上翻一页，在性能曲线列表跳到上一分类 | `list.page_up` |
| `PgDn` / `Ctrl+↓` | 下翻一页，在性能曲线列表跳到下一分类 | `list.page_down` |
| `Home` / `End` | 跳到首行 / 末行 | `list.home` / `list.end` |
| `f` | 编辑[过滤条件](QUERY.md) | `list.filter` |
| `Esc` | 清除过滤。在表头、详情或关联视图中优先返回 | `list.clear` |

过滤和表头按键适用于进程、服务、启动项和网络表格。

### 表头焦点

| 默认按键 | 动作 | 配置字段 |
|---|---|---|
| `s` | 聚焦当前排序列，再按一次返回原选中行 | `header.toggle` |
| `←` / `→` | 选择上一列 / 下一列 | `header.left` / `header.right` |
| `Space` | 按所选列排序，再按一次反向排序 | `header.sort` |

按 `↓` 或 `Home` 返回首行，`End` 跳到末行，`Esc` 返回原选中行并保留过滤条件，`f` 直接编辑过滤条件。

## 各页面按键详解

### 进程页

| 默认按键 | 动作 | 配置字段 |
|---|---|---|
| `t` | 循环切换平铺、进程树和应用分组（仅 Windows），仅本次运行有效 | `processes.tree` |
| `Space` | 折叠或展开树分支、应用组，需先清除过滤 | `processes.fold` |
| `Ctrl+Space` | 有折叠项时全部展开，否则全部折叠，需先清除过滤 | `processes.fold_all` |
| `d` | 过滤进程树时切换是否显示匹配进程的后代 | `processes.descendants` |
| `Enter` | 打开[完整进程详情](#完整进程详情) | `processes.inspect` |
| `n` | 按选中进程的 PID 查看网络端点，按 `Esc` 返回 | `processes.network` |
| `x` / `Delete` | 仅结束选中进程 | `processes.kill` |
| `X` | 结束选中进程及其全部后代，包括当前视图中隐藏的后代 | `processes.kill_tree` |

查看详情、查看端点或结束前须选中具体进程。结束操作默认需要[确认](#确认弹窗)。

#### 完整进程详情

| 默认按键 | 动作 | 配置字段 |
|---|---|---|
| `←` / `→` | 在概览、性能、连接之间循环切换 | `inspector.previous` / `inspector.next` |
| `Space` | 在概览中显示或隐藏命令行 | `inspector.reveal` |
| `c` | 复制完整字段或整行连接信息，隐藏的命令行无法复制。需终端支持 OSC 52 | `inspector.copy` |
| `x` / `Delete` | 结束当前查看的进程 | `processes.kill` |
| `Esc` | 返回来源列表 | `list.clear` |

### 性能页

| 默认按键 | 动作 | 配置字段 |
|---|---|---|
| `i` | 在性能曲线和[系统信息](#系统信息)之间切换 | `performance.info` |
| `v` | 选中 CPU 或逻辑处理器时切换单图和核心网格 | `performance.grid` |
| `Space` / `Enter` | 展开或折叠分类，在子项上收起所属分类 | `performance.toggle` |
| `←` | 返回上级或折叠当前分类 | `performance.left` |
| `→` | 展开分类、设备或分区，已展开时向下移动 | `performance.right` |

#### 系统信息

在性能页按 `i` 查看系统信息。网卡名称旁显示协商速率和双工模式，收发速率不同时分别用 ↓ 和 ↑ 标出。跨盘卷单独列出，并显示可识别的关联设备。选中的设备被移除后，重新选择设备才能跳到对应曲线。

| 默认按键 | 动作 | 配置字段 |
|---|---|---|
| `Space` | 展开或折叠 CPU 拓扑、存储分组 | `system.toggle` |
| `Enter` | 查看所选资源的性能曲线，按 `Alt+←` 返回 | `system.chart` |
| `c` | 复制选中行的完整字段值，需终端支持 OSC 52 | `system.copy` |
| `r` / `F5` | 重新读取系统信息并刷新设备列表 | `global.refresh` |

### 服务页

按 `Space`（`services.toggle`）启动或停止选中的服务。

### 启动项页

| 默认按键 | 动作 | 配置字段 |
|---|---|---|
| `i` | 查看详情和只读原因，用列表导航键滚动，按 `i` 或 `Esc` 返回 | `startup.detail` |
| `Space` | 启用或禁用启动项。对 systemd 用户单元只改变持久启用状态 | `startup.toggle` |

### 网络页

按 `u`（`network.hide_unknown_connections`）隐藏或显示没有归属 PID 的 TCP 和 UDP 连接。有 PID 但缺少进程名的连接仍会显示。默认显示全部，在 `[ui]` 中设置 `hide_unknown_connections = true` 可改为默认隐藏。

按 `Enter`（`network.detail`）跳到进程页，按 PID 筛选并选中所选端点的所属进程。再次按 `Enter` 查看详情。在进程列表按 `Esc` 返回网络页。归属未知时留在网络页。

### 历史页

| 默认按键 | 动作 | 配置字段 |
|---|---|---|
| `Space` | 回到跟随最新，按当前缩放窗口汇总覆盖时长与进程 | `history.latest` |
| `←` / `h`、`→` / `l` | 暂停跟随并移动光标，按光标所在图表列的时间桶联动统计与进程表 | `history.left` / `history.right` |
| `Shift+←` / `H`、`Shift+→` / `L` | 快速移动光标（一次 10 列） | `history.page_left` / `history.page_right` |
| `+` / `=` / `-` | 切换 5 分钟、15 分钟、1 小时、6 小时、1 天、3 天、7 天、30 天（暂停时按锚点原相对位置缩放并夹紧最新边界） | `history.zoom_in` / `history.zoom_out` |
| `[` / `]` | 设置区间起止，按所选区间统计进程 | `history.range_start` / `history.range_end` |
| `s` | 选中区间后一键放大到所选区间 | `history.zoom_selection` |
| `m` / `M` | 切换下一指标 / 上一指标并同步排序 | `history.metric` / `history.prev_metric` |
| `f` | 按进程名、PID、CPU 或内存过滤下方历史进程表 | `list.filter` |
| `t` | 在「按实例」与「按程序名聚合」之间切换 | `history.group` |
| `o` | 在主图上叠加或取消当前选中进程/程序的趋势曲线 | `history.overlay` |
| `Enter` | 展开/折叠多实例同名分组，或在核验 PID 与启动时间一致时跳转到实时进程页 | `history.inspect` |
| `↑` / `↓`、`PgUp` / `PgDn`、`Home` / `End` | 始终滚动和定位下方进程表 | 同列表导航 |
| `Esc` | 依次清除过滤、取消区间选择、退出光标查看回到跟随最新 | `list.clear` |

历史页支持 `Tab` / `Shift+Tab` 正常切换顶层标签页；历史记录本身只读，不支持在历史页直接结束进程。

鼠标操作：悬停高亮指标标签、表头、表格行、滚动条和图表竖线十字光标；单击或滚轮切换指标标签；单击非窄屏表头切换对应指标并排序；单击图表定位时间光标，按住左键拖拽选择时间区间，滚轮在图表上缩放；单击进程行选中，单击同名分组前的 `▸`/`▾` 展开或折叠；支持表格滚轮与滚动条拖动。

### 设置页

在「历史记录」分类下可查看当前状态、数据库路径、占用空间与可查范围，按 `c`（`settings.clear_history`）弹出独立确认框清除全部历史数据（只读模式下禁用清除）。

| 默认按键 | 动作 | 配置字段 |
|---|---|---|
| `←` / `→` | 切换设置分类 | `settings.prev_category` / `settings.next_category` |
| `↑` / `↓`、`Home` / `End` | 选择字段 | 同列表导航 |
| `Enter` | 编辑字段或录入新的主键 | `settings.edit` |
| `←` | 编辑时选择上一选项 | `settings.prev_option` |
| `→` / `Space` | 编辑时选择下一选项 | `settings.next_option` |
| `Insert` | 追加备用键 | `settings.add` |
| `Delete` | 恢复当前动作的全部默认按键 | `settings.reset` |
| `c` | 在「历史记录」分类下清除全部历史数据（只读禁用） | `settings.clear_history` |
| `Esc` | 浏览时返回监控页，也可按 `F3` 或 `q` | `settings.back` |

浏览设置时，`Tab` 切换到进程页，`Shift+Tab` 切换到历史页。编辑选项或文本时，用 `Enter` 保存、`Esc` 取消。

按 `F3` 后按 `←` 进入「高级设置」。选中快捷键，按 `Enter` 替换主键并保留备用键，或按 `Insert` 追加。按下目标组合键后自动保存，有冲突时继续等待。要绑定 `Esc`，依次按 `Esc`、`Enter`。连按两次 `Esc` 取消录入。

## 过滤编辑与确认弹窗

### 过滤编辑

过滤框和设置页的文本框都支持 `←` / `→` 移动光标，`Home` / `End` 跳到开头或末尾，`Backspace` / `Delete` 分别删除光标前后的字符。左键点击文本框外部等同于按 `Enter`，点击取消按钮仍会放弃修改。

按 `f` 编辑过滤条件，`↑` / `↓` 切换候选，`Tab` 或单击候选补全字段、运算符、值或逻辑连接词，`Enter` 应用，`Esc` 放弃本次修改。输入 `(` 自动配对，在空括号内按 `Backspace` 删除整对。详见[组合条件](QUERY.md#组合条件)。编辑键固定，只有 `Ctrl+C` 仍可触发全局操作。

### 确认弹窗

结束进程、启停服务和切换启动项默认需要确认。直接按快捷键操作时可用 `[safety] confirm_dangerous = false` 跳过确认。只读模式下无法执行这些操作。

- `y` / `Y` 确认。弹窗显示不完整时确认键无效。
- `n` / `N` / `Esc` 取消。
- `R`（跟随 `global.reload`）重载配置，成功后取消当前确认。
- 除上述按键和 `Ctrl+C` 外，其他按键均无效。

## 配置文件的按键设置

### 配置文件与生效方式

在[配置文件](ARCHITECTURE.md#9-配置)中只写需要修改的字段，保存后按 `R` 重载。

### 分组与字段

表格中的 `分组.字段` 对应 `[keybindings.分组]` 下的字段。例如 `global.refresh` 对应 `[keybindings.global]` 下的 `refresh`。

### 按键字符串写法

每个字段的值可以是单个字符串，或非空字符串数组：

```toml
reload = "F8"
refresh = ["r", "F5"]
```

- **数组**：首项为主键，其余为备用键。重复项会自动去重。
- **字符串格式**：修饰键与主键用 `+` 连接，例如 `Ctrl+Up`、`Shift+Tab`、`Alt+Shift+F2`。
  修饰键可写 `Ctrl`（或 `Control`）、`Alt`、`Shift`，不区分大小写，同一修饰键不能重复，
  多个修饰键顺序任意。箭头按键写名称 `Up` / `Down` / `Left` / `Right`，不支持直接写 `↑` 等符号。
- **命名按键**（不区分大小写）：`space`、`enter`（或 `return`）、`tab`、`backtab`、
  `esc`（或 `escape`）、`delete`（或 `del`）、`backspace`、`insert`（或 `ins`）、
  `up`、`down`、`left`、`right`、`pageup`（或 `pgup`）、`pagedown`（或 `pgdn`）、
  `home`、`end`、`f1` 到 `f24`。
- **单个字符**：字母区分大小写，`R` 与 `r` 是两个不同按键；`Shift+r` 与 `R` 等价。
  标点符号按键会因键盘布局而不同，请直接写最终字符；`Shift` 加非字母标点的写法
  （如 `Shift+1`）会被拒绝。`+` 本身可写为 `Ctrl++` 之类。
- `Ctrl+C` 及其组合（如 `Ctrl+Shift+C`）保留用于随时退出，不能出现在配置中；
  写入后会按非法取值回退默认。
- 非法写法示例：空字符串、`Ctrl+`、`Alt+Alt+x`、`F0`、`F25`、`xy`、`Shift+1`、
  未知名称 `Foo+Up`。
- 终端兼容说明：传统终端可能把 `Ctrl+Space` 上报为空字节，程序会识别为
  `Ctrl+Space`；若终端本身把该组合用于输入法切换等用途，需要在终端设置中调整。

### 配置示例

```toml
[keybindings.global]
refresh = ["F6", "Ctrl+r"]   # 帮助菜单显示 F6 和 Ctrl+r

[keybindings.processes]
kill = ["K", "Delete"]       # 底部提示显示 K，Delete 仍可用

[keybindings.services]
toggle = "Enter"             # 服务页用 Enter 启停服务
```

### 冲突、交换与回退

交换两个同作用域动作的按键时，需要同时修改两个字段，使最终映射没有冲突：

```toml
[keybindings.global]
quit = "r"
refresh = ["q", "F5"]
```

只改 `quit = "r"` 会与默认的 `refresh = ["r", "F5"]` 冲突，此时 `global.quit` 会被判定无效并回退为 `q`。

不同页面可以复用按键。作用范围重叠时，主键和备用键都参与冲突检查。发生冲突的自定义字段会回退到默认值，程序会重复检查直到冲突消失。单个字段无效不会影响其他有效绑定。

### 提示与固定按键

底栏显示主键，帮助菜单列出主键和备用键。窄窗口优先显示主键。

`Ctrl+C`、过滤编辑键和确认弹窗中的确认与取消键固定。弹窗内的重载键跟随 `global.reload`。
