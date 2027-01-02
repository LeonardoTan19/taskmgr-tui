# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.9](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.3.8...v0.3.9) - 2027-01-02

### Added

- *(history)* 优化历史视图交互、分桶对齐与进程分析
- *(history)* 引入自动资源历史记录与历史视图
- *(query)* 统一 Searchable 字段元数据并支持别名查询与补全
- *(filter)* 支持组合查询、语法高亮和响应式补全
- *(process)* 从网络页定位所属进程并支持在详情页结束进程
- *(system)* 展示网卡链路参数并在设备移除后保护原选择

### Fixed

- *(history)* 修复 Windows 文件锁 PID 读取与锁测试竞态
- *(tests)* 同步 Windows 测试中的 Sampler 接口变更
- 完善历史页鼠标交互并消除构建警告
- *(history)* 让光标、悬浮和选区高亮与图表时间区间对齐
- *(settings)* 选项组件失焦后提交保存，与文本输入框行为一致
- *(history)* 修复历史加载与并发进程分组并拆分设置分类

### Other

- *(history)* 移除手动录制与离线回放
- *(terminal)* 修正桌面布局输入坐标并验证高连接数下的采集开销
- *(process)* 用隔离进程验证单进程与进程树操作的安全边界
- 规划以自动资源历史替代手动录制与回放
- *(release)* 自动提交 WinGet 更新并补充安装说明

## [0.3.8](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.3.7...v0.3.8) - 2026-12-27

### Added

- *(network)* 添加隐藏未知连接的选项和快捷键

### Fixed

- *(i18n)* 显式引用高级设置翻译键并整理中英文条目顺序
- *(terminal)* 退出时清理鼠标输入并在收到终止信号后恢复终端
- *(preview)* SVG 预览使用单元格下划线颜色并重新生成 README 截图
- *(startup)* 加强启动项并发写入保护，补全 Windows 启动项枚举和搜索

### Other

- *(ui)* 简化设置页布局并隐藏系统页连续重复的标签
- 移除登录会话页及其数据采集和配置
- 合并重复用例，精简导航、设置和启动项测试
- *(ui)* 统一页签导航和小窗口布局处理
- *(ui)* 将设置页融入公共布局，分离页面导航与数据采集
- *(sources)* 减少进程、磁盘和网络采样开销，优化启动项查询与服务轮询

## [0.3.7](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.3.6...v0.3.7) - 2026-12-27

### Added

- *(ui)* unify text editing and improve navigation and compact charts
- *(collect)* 支持 GPU 按需采样并在恢复时重建利用率基线
- *(collect)* 支持为服务、登录会话和启动项配置按需刷新
- *(system)* 显示虚拟化环境和 CPU 插槽，支持展开核心拓扑
- *(ui)* 统一性能页与系统信息页的存储分组，默认折叠分区和辅助挂载
- *(ui)* 新增系统信息页，缓存静态信息并支持跳转到设备性能曲线
- *(ui)* 性能页新增逻辑处理器网格，紧凑布局显示资源读数与趋势
- *(ui)* 优化性能页磁盘层级与资源读数，平滑采样间曲线并统一页面分隔线
- *(processes)* 在 Linux 和 Windows 显示磁盘与网络利用率并为进程速率着色
- *(processes)* 增加磁盘与网络速率列，稳定分组滚动并恢复性能图点阵

### Fixed

- *(processes)* 统一进程磁盘计数来源并标记 TCP 统计不全和共享归属

### Other

- *(ui)* 修正彩色模式下图表网格的行号并排序翻译键
- 精简 README 和按键手册，梳理产品方向与架构设计
- *(ui)* 将采样、日志和快捷键收进高级设置并移除全局语言切换键
- *(ui)* 进程详情与网络页共用端点表格并复核订阅版本
- *(ui)* 移除进程快速查看面板，默认按 Enter 打开完整详情
- *(ui)* 将系统信息并入性能页并精简主导航
- *(windows)* 验证默认进程页不触发启动项 PowerShell 枚举
- 明确实时监控精简计划与按需采样架构
- *(metrics)* 统一资源指标计算与显示，保留性能曲线中的缺失读数

## [0.3.6](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.3.5...v0.3.6) - 2026-12-26

### Added

- *(ui)* 统一离线预览渲染入口并更新 README 进程页截图
- *(ui)* 支持折叠侧栏，优化表格交互并恢复网络性能图样式
- *(ui)* 增加性能概览卡片并统一列表页过滤交互
- *(ui)* 重构任务管理器导航与进程页资源视图
- *(config)* 隐藏未识别配置键并提示删除
- *(config)* 支持配置后台采样间隔倍率

### Fixed

- *(ui)* 统一选中行标记并修复性能卡片选中遮罩
- *(ui)* 修复 Windows Terminal 表格刷新闪烁并统一悬停与选中行高亮

### Other

- *(ui)* 统一页面页脚渲染并复用详情文本换行逻辑
- 明确任务管理器产品方向与核心页面重构计划
- 按场景合并重复用例并精简低价值测试
- *(keys)* 拆分表头按键分组并清理历史遗留命名
- *(bench)* 补齐进程树与性能页复用基准并修复历史时间漂移

## [0.3.5](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.3.4...v0.3.5) - 2026-12-24

### Added

- *(ui)* 统一页面路由和输入分层，支持历史导航与自适应布局
- *(ui)* 统一表头与鼠标交互，支持五张数据表排序和悬停高亮

### Other

- *(ui)* 精简页面路由与输入处理，复用测试工具并合并重复用例
- *(ui)* 拆分进程详情与性能图表，统一主题样式和确认弹窗

## [0.3.4](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.3.3...v0.3.4) - 2026-12-24

### Added

- *(ui)* 精简监控界面提示，新增可操作的快捷键帮助浮窗
- *(startup)* 支持多来源启动项管理与 systemd 用户单元启停
- *(processes)* 新增完整进程详情、可点击的分栏及实例级 TCP 流量历史

## [0.3.3](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.3.2...v0.3.3) - 2026-12-23

### Added

- *(network)* 新增跨平台网络端点页与进程联动，统一采样、查询和国际化管理 ([#22](https://github.com/LeonardoTan19/taskmgr-tui/pull/22))

### Other

- *(redame)* 优化 Hero 图，精简描述
- *(readme)* 增加界面预览截图

## [0.3.2](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.3.1...v0.3.2) - 2026-12-21

### Other

- 将 refactor 提交纳入 release-plz 发布触发规则
- 对齐架构文档并增加文档路径校验
- *(app)* 拆分动作分发、确认流程、录制与设置模块
- *(store)* 为快照发布与帧刷新注入时钟
- *(collect)* 将采样线程拆分为独立 worker 模块
- *(query)* 按特性收敛库公开接口并拆分过滤表达式
- *(sources)* 拆出变更核验与进程测试模块
- *(core)* 统一服务、启动项与登录会话状态模型

## [0.3.1](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.3.0...v0.3.1) - 2026-12-21

### Added

- 展示 Windows 磁盘分区层级、卷区段映射与设备级 I/O

### Other

- 补强查询、磁盘、曲线与回放的回归测试并精简重复代码
- 更新 0.3.0 发布进度与后续里程碑规划

## [0.3.0](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.2.1...v0.3.0) - 2026-12-21

### Added

- [**breaking**] 展示 Linux 磁盘与分区层级，录制和回放仅支持 JSONL v2

### Other

- 按单调时钟逐列刷新性能曲线并保留峰谷
- 复用性能页设备列表并补充输入延迟基准

## [0.2.1](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.2.0...v0.2.1) - 2026-12-21

### Added

- 支持实时监控界面的鼠标操作、滚动条和点击确认

## [0.2.0](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.1.9...v0.2.0) - 2026-12-20

### Added

- 支持共享进程查询、Windows 应用分组与默认视图配置

### Other

- 跳过 PR 开发版打包并与正式发布共享编译缓存
- 上传双平台开发版并限制触发版本升级的提交类型

## [0.1.9](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.1.8...v0.1.9) - 2026-12-20

### Added

- 支持录制回放、区间统计、双文件对比与 CSV 导出

### Other

- 更新架构设计基线至 v1.7.0，规划后续里程碑

## [0.1.8](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.1.7...v0.1.8) - 2026-12-15

### Added

- 新增设置页面，支持配置编辑与快捷键录入

### Other

- 移除 README 中的设置页说明
- 优化进程过滤与历史同步并引入 Criterion 基准

## [0.1.7](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.1.6...v0.1.7) - 2026-12-15

### Added

- 完善列表翻页与进程树折叠快捷键并新增按键手册
- 性能页内存图表纵轴按内存容量固定上限

### Other

- 修复内存图表代码格式
- 移除旧版平铺按键配置兼容

## [0.1.6](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.1.5...v0.1.6) - 2026-12-15

### Other

- 在进程行与用户缓存间共享用户名和 UID 字符串
- 精简进程行并仅为录制目标采集扩展指标
- 以百分之一为单位压缩 CPU 和 GPU 历史使用率
- 分离性能历史和实时快照，按设备顺序共享 ID 表
- 精简 README，恢复按键速查表和简明配置示例
- 后台采样间隔加倍，按需构建进程树并增量更新性能历史

## [0.1.5](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.1.4...v0.1.5) - 2026-12-15

### Added

- 仅在只读模式下显示只读徽标
- 表头聚焦时状态栏提示按列正序/逆序排序
- 进程页状态栏显示选中进程摘要并简化详情提示

### Fixed

- *(test)* 自检测试轮询等待 CPU 读数，修复 Windows 偶发失败

### Other

- 加强录制字段、快捷键作用域和页面状态的回归断言
- *(test)* 删除无断言测试并精简页签切换测试
- *(ui)* 拆分页签并统一状态栏与列表组件

## [0.1.4](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.1.3...v0.1.4) - 2026-12-14

### Added

- 显示进程所属用户并明确是否可请求结束进程
- 进程启动时间按系统时区显示为可读时间

## [0.1.3](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.1.2...v0.1.3) - 2026-12-14

### Added

- 支持命令行与 TUI 录制系统和指定进程的 JSONL 性能数据
- 按作用域重构键位系统，支持组合键、多键绑定和冲突回退
- 启动项支持按名称、状态和来源过滤

### Fixed

- 过滤输入时独占状态栏，避免残留进程提示和条目详情

## [0.1.2](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.1.1...v0.1.2) - 2026-12-14

### Added

- 实现进程树、分层性能监控、服务与启动项管理及配置热重载

## [0.1.1](https://github.com/LeonardoTan19/taskmgr-tui/compare/v0.1.0...v0.1.1) - 2026-12-14

### Fixed

- 修正安装脚本中 SHA256 校验文件的下载地址

## [0.1.0](https://github.com/LeonardoTan19/taskmgr-tui/releases/tag/v0.1.0) - 2026-12-14

### Added

- 实现分域采样、历史图表与性能监控页（里程碑 2）
- 实现终端进程列表、只读模式与进程身份核验（里程碑 1）

### Other

- 添加 GitHub Actions 构建与 release-plz 发布流程 ([#1](https://github.com/LeonardoTan19/taskmgr-tui/pull/1))
- 修订 taskmgr 架构设计基线至 v1.1.0
- 初始化项目与架构文档
