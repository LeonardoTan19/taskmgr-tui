# 查询与过滤

在进程页按 `f`，输入 `memory>=1GiB`，按 `Enter` 查看至少占用 1 GiB 内存的进程。编辑时按 `Esc` 放弃修改，退出编辑后按 `Esc` 清空过滤。各页独立保存查询。性能页不支持过滤。

## 字段与语法

按 `f` 输入关键词、字段条件或组合表达式，按 `Enter` 应用。关键词按子串匹配。字段名、文本和英文运算符都不区分大小写。

### 组合条件

| 操作 | 符号 | 英文写法 | 示例 |
|---|---|---|---|
| 与 | `&&` | `AND` | `name:chrome AND cpu>10%` |
| 或 | `\|\|` | `OR` | `name:chrome OR name:firefox` |
| 非 | `!` | `NOT` | `NOT user:root` |
| 包含 | `:` | `contains` | `name contains "Visual Studio"` |
| 不包含 | `!:` | `not contains` | `name not contains helper` |
| 等于 / 不等于 | `=` / `!=` | | `pid!=123` |
| 开头匹配 | `^=` | `startsWith` | `name^=code` |
| 结尾匹配 | `$=` | `endsWith` | `name endsWith .exe` |

先计算 `NOT`，再计算 `AND`，最后计算 `OR`。用括号改变顺序。例如，要查找占用至少 1 GiB 内存、名称包含 Chrome 或 Firefox 的进程，并排除辅助进程，可以输入

```text
(name:chrome || name:firefox) && memory>=1GiB && !name:helper
```

英文逻辑运算符用空格分隔。双引号中的空格、括号和运算符按原文匹配，例如 `name contains "A AND B"`。在引号内用 `\"` 表示双引号，用 `\\` 表示反斜杠。搜索关键词本身为 `AND`、`OR` 或 `NOT` 时也要加双引号。

### 编辑与补全

光标在末尾或自动配对的右括号前时，输入框会根据当前页面和已输入的内容显示候选。空间足够时，列表在顶部搜索框下方或底部过滤框上方展开，最多显示 3 行。用 `↑` / `↓` 滚动查看更多候选。空间不足时，光标后用不同颜色预览待补全的部分。按 `Tab` 或单击列表中的候选填入草稿。按 `Enter` 才会应用，也可以忽略提示直接输入关键词。

输入 `(` 会自动配对，输入 `)` 跳过已有的右括号，空括号内按 `Backspace` 删除整对。填好一个条件后可补全逻辑运算符，再选择下一个字段。输入关键词后加空格也可以触发逻辑运算符补全。表达式不完整、引号未闭合或字段值格式错误时，输入框会标红，按 `Enter` 保留草稿和上次生效的条件。

- 在进程页输入 `mem`，选择 `memory>=`，输入 `512`，再按 `Tab` 补成 `memory>=512MiB`。
- 在服务页输入 `status=r` 可补全为 `status=running`，启动项页会提示 `enabled`、`disabled` 等状态。
- 在网络页输入 `protocol=` 可选择 `TCP` 或 `UDP`。这些值是常用示例，实际结果取决于当前数据。

### 页面字段

| 页面 | 可用字段 | 示例 |
|---|---|---|
| 进程 | `name`、`user`、`pid`、`ppid`、`cpu`、`memory`、`disk`、`network` | `name:worker`、`ppid=42`、`cpu>=10%`、`memory>512MiB`、`disk>=1MiB`、`network>0`（速率按每秒字节数比较） |
| [启动项](KEYBINDINGS.md#启动项页) | `name`、`status`、`detail`（路径）、`source`、`scope`、`command`、`context` | `command:worker.exe`、`source=StartupTask`、`source=systemd`、`scope=machine`、`status=disabled`、`status=static`、`status=generated` |
| 服务、用户 | `name`、`status`、`detail` | `status=运行中`、`detail:system` |
| 网络 | `protocol`、`local`、`remote`、`ip`、`port`、`state`、`pid`、`name` | `port:443`、`state=LISTEN`、`remote:192.168.` |

字段别名可以直接用于查询和补全，沿用原字段的类型和运算符。例如，`mem>=1GiB` 与 `memory>=1GiB` 等价。候选值只用于提示，仍可输入其他有效值。

| 页面 | 别名 → 字段 |
|---|---|
| 进程 | `mem` → `memory`、`net` → `network`、`parent` → `ppid`、`owner` → `user` |
| 网络 | `proto` → `protocol`、`status` → `state`、`process` → `name` |
| 启动项、服务 | `state` → `status` |
| 启动项 | `cmd` → `command` |

- 文本用 `:` 匹配子串，用 `=` 匹配完整字段。状态可用稳定的英文名称查询，例如 `status=running`。TUI 还匹配当前语言的译文，服务状态也匹配系统原文。
- PID、父 PID 和端口用 `:` 或 `=` 精确匹配。直接输入数字仍可匹配部分 PID。网络的 `ip` 和 `port` 同时查找本地和远端；独立的 `ip` 和 `port` 条件各自匹配任一侧，需要地址与端口来自同一侧时，使用完整的 `local=127.0.0.1:443` 或 `remote=127.0.0.1:443`。
- CPU 和内存支持 `>`、`>=`、`<`、`<=`、`=` 和 `:`（等于）。CPU 可省略百分号。内存用整数，默认单位为字节，支持 B、KiB、MiB、GiB、TiB、PiB、EiB。缺失值不参与比较，包括 `!=` 和 `!:`。对整个条件使用 `NOT` 时，所有未匹配的行都会被选中。
- 无法识别的字段按原文搜索，例如 `:8080` 和 `[::1]:53`。

例如，输入 `123` 可以匹配 PID 为 1234 的进程，输入 `pid=123` 只匹配 PID 为 123 的进程，输入 `ppid=123` 则查找它的直接子进程。进程树会保留匹配行的祖先，按 `d` 可切换是否显示后代。更多操作见[按键手册](KEYBINDINGS.md)。
