# 查询与过滤

在进程页按 `f`，输入 `memory>=1GiB`，按 `Enter` 查看至少占用 1 GiB 内存的进程。编辑时按 `Esc` 放弃修改，退出编辑后按 `Esc` 清空过滤。各页独立保存查询。性能页不支持过滤。

## 字段与语法

按 `f` 输入关键词或一个字段条件，按 `Enter` 应用。关键词按子串匹配，不区分大小写。字段名也不区分大小写。

| 页面 | 可用字段 | 示例 |
|---|---|---|
| 进程 | `name`、`user`、`pid`、`ppid`、`cpu`、`memory`、`disk`、`network` | `name:worker`、`ppid=42`、`cpu>=10%`、`memory>512MiB`、`disk>=1MiB`、`network>0`（速率按每秒字节数比较） |
| [启动项](KEYBINDINGS.md#启动项页) | `name`、`status`、`detail`（路径）、`source`、`scope`、`command`、`context` | `command:worker.exe`、`source=StartupTask`、`source=systemd`、`scope=machine`、`status=disabled`、`status=static`、`status=generated` |
| 服务、用户 | `name`、`status`、`detail` | `status=运行中`、`detail:system` |
| 网络 | `protocol`、`local`、`remote`、`ip`、`port`、`state`、`pid`、`name` | `port:443`、`state=LISTEN`、`remote:192.168.` |

- 文本用 `:` 匹配子串，用 `=` 匹配完整字段。状态可用稳定的英文名称查询，例如 `status=running`。TUI 还匹配当前语言的译文，服务状态也匹配系统原文。
- PID、父 PID 和端口用 `:` 或 `=` 精确匹配。直接输入数字仍可匹配部分 PID。网络的 `ip` 和 `port` 同时查找本地和远端；独立的 `ip` 和 `port` 条件各自匹配任一侧，需要地址与端口来自同一侧时，使用完整的 `local=127.0.0.1:443` 或 `remote=127.0.0.1:443`。
- CPU 和内存支持 `>`、`>=`、`<`、`<=`、`=` 和 `:`（等于）。CPU 可省略百分号。内存用整数，默认单位为字节，支持 B、KiB、MiB、GiB、TiB、PiB、EiB。缺失值不参与比较。
- 无法识别的字段或条件按原文搜索，例如 `:8080` 和 `[::1]:53`。

例如，输入 `123` 可以匹配 PID 为 1234 的进程，输入 `pid=123` 只匹配 PID 为 123 的进程，输入 `ppid=123` 则查找它的直接子进程。进程树会保留匹配行的祖先，按 `d` 可切换是否显示后代。更多操作见[按键手册](KEYBINDINGS.md)。
