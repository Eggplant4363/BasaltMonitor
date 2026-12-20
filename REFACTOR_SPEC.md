# BasaltMonitor 重构规格书（Spec）

版本：spec-v1（2026-12-20）
范围：`D:\Document\Project\BasaltMonitor`（当前 v2.1.24，单文件 `src/main.rs` 4091 行）
原则：**行为等价重构**——用户可感知功能保持不变；稳定性与结构问题一次性清偿；不夹带新功能。
发布约束（用户规矩）：不 bump 版本、不 commit/tag、不打包发布，除非用户明确说发布。

---

## 1. 背景与目标

- 现状： rapid iteration 下单文件膨胀到 4091 行；本会话连续暴露一类稳定性缺陷：
  实例挂死（消息泵停摆）、托盘菜单与主窗口显隐耦合、状态镜像失同步。
- 目标：
  1. 模块化解剖单文件， unsafe 与共享静态收敛到平台层；
  2. 消除"挂死"这一类缺陷的根因与盲区（加心跳看门狗）；
  3. 建立可复现的回归手段（单测 + 手动清单 + 截图对比）；
  4. 文档与帮助文本与实现一致。

---

## 2. 功能规格（完整清单）

### F1 HUD 卡片（主窗口）
- 内容：服务状态点+文案（offline / idle / reading / generating / loading，各带语义色）、
  PP（prefill tok/s）、TG（decode tok/s）、footer（按内容条件显示）、图钉图标、齿轮入口。
- 位置：`cfg.x/y`（egui 点）持久化；卡片体拖拽移动，拖停即存盘；首跑无配置时落在
  所在显示器右上；面板"重置位置"恢复默认。
- 置顶：图钉切换 `WindowLevel::AlwaysOnTop / Normal`，仅在变化时发命令（防每帧事件）。
- 透明与圆角：整窗透明；多表面（卡片+面板）联合矩形做圆角 clip region（物理像素），
  几何不变时不重建 region。
- 缩放：`k = font_size / 14.0` 驱动全部尺寸/字号/间距/圆角；面板打开期间冻结 k
  （防滑杆拖拽自指振荡）。
- 皮肤：Dark / Light / 跟随系统（注册表 `ImmersiveColorSet` 轮询 + `WM_SETTINGCHANGE`）。

### F2 统一设置面板（快捷动作 + 设置同板）
- 打开：齿轮点击、托盘菜单"打开设置"、F2、启动参数 `--settings`；锚点在触发点右下方并
  clamp 到显示器；0.18s 上升动画；面板对卡片模态（卡片 child disable）。
- 关闭：失焦（400ms 宽限）、Escape。
- 行（7 行 + 顶部快捷区 + 底部动作区）：
  1. 取消置顶/置顶；2. 重置位置；
  3. 服务地址：host 文本框 + port 文本框（`parse_port_text` 校验，回写 `cfg.port`）；
  4. 字体大小滑杆（存盘节流 ≥300ms，日志节流）；
  5. 字重 pills：常规/中等/加粗（对应内嵌 Noto Sans SC 400/500/700）；
  6. 皮肤 pills：深色/浅色/跟随系统；
  7. 开机启动开关（注册表 Run 键）；
  8. 任务栏开关（条显隐）；
  9. 主窗口开关（`hud_hidden`，同时关面板）；
  底部：恢复默认、退出。
- 尺寸由共享度量函数 `panel_width/panel_height/settings_row_rect` 派生（有单测）。

### F3 任务栏条（独立 Win32 线程 + GDI 绘制）
- 胶囊内容：状态点+名、PP、TG；几何常量与 Argus 0.9.1 对齐（逻辑像素 × DPI scale，
  有单测覆盖 150% 场景）；共享文本基线；点为手工抗锯齿圆盘。
- 透明：colorkey（`LWA_COLORKEY`）；`HTTRANSPARENT` 点击穿透；`WS_EX_TOPMOST|NOACTIVATE|TOOLWINDOW`。
- 放置：`SHAppBarMessage` 取任务栏行矩形；遍历 `Shell_TrayWnd` 子链，避开左半行内可见
  小窗（Argus 等）；无障碍时贴行左；边距/间隙一个胶囊 gap；每 tick 重断 topmost。
- 任务栏隐藏/尺寸非法时自我隐藏；`taskbar_stats=false` 时隐藏；线程启动延迟 4s
  （等主线程 DWM 合成就绪的权宜之计，重构时替换为显式就绪信号）。
- 数据：共享 `Arc<Mutex<Summary>>` 采样（1s timer）。

### F4 系统托盘
- 图标 + tooltip；右键菜单：打开设置 / 显示隐藏悬浮窗 / 退出；双击图标 = 打开面板。
- 消息与菜单属主：**专用 0×0 工具窗（类 `BasaltTrayMsg`）**，与主窗口显隐解耦；
  子类化窗口 proc；`TrackPopupMenu` 前 `SetForegroundWindow`、后 `PostMessage(WM_NULL)`。
- 动作送达：`send()` 内按**窗口真实可见性**（`IsWindowVisible`）在 Win32 层立即
  Show/Hide 主窗口（隐藏窗口不出帧，egui 侧命令要等帧，必须 Win32 先行），再发 channel、
  再 `request_repaint`。
- 主题变化经 `WM_SETTINGCHANGE` 转发。

### F5 主窗口显隐（hud_hidden）
- 三个入口：启动配置隐藏（首帧一次性 `ViewportCommand::Visible(false)`）、托盘菜单切换、
  面板主窗口开关。任一入口隐藏后，托盘菜单必须仍然可用（F4 的 Win32 先行保证）。
- 打开设置隐含取消隐藏（托盘语义）。

### F6 指标轮询
- 后台线程 1s 周期：HTTP 取服务指标 → `summarize`（state/pp/tg，live-prefill 优先、
  回退首个合格请求、TG 取首个 decode 值，均有单测）→ 写 `Summary` → `request_repaint`。
- 每轮 `catch_unwind` 隔离依赖 panic；失败计数 + 节流日志；恢复日志；
  卡面 watchdog：Summary 陈旧 ≥8s 告警（60s 节流）。

### F7 配置持久化
- JSON：`%APPDATA%/basalt-monitor.json`；serde `default` 补齐缺字段；旧版 `light` bool 迁移；
  拒 BOM/垃圾；往返单测；滑杆拖拽节流写盘；退出路径强制终写；`--reset` 删除文件。

### F8 开机自启
- 注册表 Run 键写入/删除（`apply_autostart`），随配置开关即时生效。

### F9 单实例
- 命名文件映射（会话局部名 `basalt-monitor-hud`，PAGE_READWRITE 仅占名）；
  第二实例日志+stderr 提示后退出；`GetLastError` 先清零防误判"已在运行"。

### F10 日志
- 文件日志（`%APPDATA%/basalt-monitor/basalt-monitor.log`），1MB 轮转；panic hook 记位置；
  交互动作均有日志行（本会话新增：autostart/taskbar/main-window/pin 切换）。

### F11 CLI
- `--version/-V`、`--help/-h`、`--reset`、`--settings`（启动开面板）。

### F12 字体
- 内嵌 Noto Sans SC 子集 400/500/700（OFL 1.1，97 字覆盖 UI 文案）；插入 Proportional
  回退链，选定字重优先；Latin 仍走 Ubuntu。

### F13 打包安装
- NSIS 安装器（`packaging/nsis-installer.nsi`，`APP_VERSION` 与 `VERSION` 双源，重构时单源化）；
  winres 嵌入 icon.ico；安装目录 `D:\Software\BasaltMonitor`。

### F14 键盘
- Escape：面板开=关面板；面板关=退出。F2：面板开合切换。

---

## 3. 非功能需求

- **稳定性（最高优先）**：UI 线程消息泵任何路径不得阻塞/停摆；独立看门狗线程每 2s 采样
  "主循环心跳"原子计数，>5s 未跳动记 warn（含最后交互动作名）；配置写盘移入专用写线程；
  禁止 UI 线程内文件 IO 热路径。
- **unsafe 收敛**：消灭 `static mut` 裸访问与 `AtomicPtr` 手工 cast；平台层状态用
  `OnceLock`/`Mutex`/channel 封装；跨线程共享用 `Arc<Mutex<T>>` 或消息传递。
- **性能**：空闲 CPU 近零（1Hz repaint）；GDI 字体对象与文本度量缓存（现状每 paint 每 run
  `CreateFontW`+`GetTextMetricsW`）；hwnd 缓存（现状每帧 `FindWindowW`）。
- **DPI**：per-monitor aware；条用 `GetDpiForSystem`；150% 为基准验证场景。
- **可观测**：交互/可见性/菜单/挂死心跳全有日志行；日志轮转保留。
- **兼容**：配置 schema 不变 + 迁移；Linux 侧仅要求编译通过（strip/tray 为 cfg(windows)）。
- **可访问性**：面板文本对比度 WCAG AA 单测保留。

---

## 4. 现状审查结论（问题清单）

| 级 | 问题 | 证据 | 重构对策 |
| --- | --- | --- | --- |
| P0 | 实例挂死：消息泵停摆，托盘/面板/POST 全失灵（08:56–09:02 会话复现） | 挂死期 `WM_CLOSE`/`WM_COMMAND` 均无反应；进程 Responding=True、CPU 空转 | 心跳看门狗 + 写盘移出 UI 线程 + 消除重入路径；根因若再犯由看门狗留证 |
| P0 | 显隐状态多副本失同步（镜像 vs egui 侧） | 面板开关隐藏后"打开设置"死锁；已改真实状态查询止血 | 单一 `WindowVis` 所有权 + 唯一 setter 原子地应用 Win32+egui+配置 |
| P0 | 托盘菜单属主曾挂主窗口（隐藏即失效）；菜单捕获未清理 | 08:48 用户现场"右键没效果" | 已修（专用窗 + SetForegroundWindow/WM_NULL）；重构保持并加单测注释锚 |
| P1 | 全文件 `static mut`、`AtomicPtr` 裸 cast（win_tray、taskbar_strip） | 代码审查 | 平台层安全封装；strip 数据改 `Arc<Mutex<Stats>>` 或命令队列 |
| P1 | strip 线程 4s sleep 权宜、每 paint 建字体/度量 | 代码注释自述 | 就绪信号化；字体/度量缓存 |
| P1 | 每帧 `FindWindowW`/`GetWindowRect`/region 重建比较 | update() 审查 | hwnd 缓存；region 比较保留但 hwnd 缓存 |
| P2 | colorkey 硬边 vs Argus 软 alpha；避障仅左半行小窗 | 已披露的视觉差异 | 本期不动（行为等价），列入 backlog |
| P2 | 帮助文本称"右键卡片可打开菜单"，实现无卡片菜单 | `--help` 审查 | 修文案 |
| P2 | VERSION 双源（main.rs / nsi） | 发布流程 | 单源（include 或 build.rs 生成） |
| P3 | 单文件 4091 行；单测仅纯函数 23 个 | 审查 | 模块拆分 + 状态机单测 + 集成清单脚本 |

---

## 5. 重构方案

### 5.1 模块解剖（src/ 树）
```
main.rs            引导：panic hook、CLI、锁、日志 init、eframe::run_native
app.rs             App 编排：update() 循环、可见性状态机、面板生命周期
config.rs          Config / load / save / migrate / autostart / reset
metrics.rs         ServerCfg / fetch_metrics / summarize / State / Summary / fmt_rate
theme.rs           Palette / palette_visuals / 系统主题探测
ui/card.rs         卡片绘制与交互（拖拽、图钉、齿轮）
ui/panel.rs        面板行与控件（服务地址、滑杆、pills、开关、动作区）
ui/widgets.rs      pill_button / menu_row / text_field / value_slider /  paint_* 助手
platform/mod.rs    cfg 门控入口
platform/win/{tray,strip,native,single_instance}.rs
platform/unix/*.rs 编译桩
```
拆分纪律：先纯移动（行为零变化，测试绿），再改结构。

### 5.2 状态所有权规则
- **可见性**：唯一枚举 `WindowVis{Shown,Hidden}` 存于 App；唯一 setter
  `set_vis(target)` 原子完成：Win32 `ShowWindow` → egui `ViewportCommand` → 配置持久化 →
  日志。所有入口（启动、托盘、面板开关、打开设置隐含取消）只调它。
- **托盘**：`win_tray` 内部状态改 `OnceLock`+`Mutex`；菜单/消息仍在主线程 proc，
  但不再暴露 `static mut`。
- **strip**：线程内自持 `Stats`；共享数据经 `Arc<Mutex<Summary>>`（已有）；字体/度量缓存。
- **配置写**：专用写线程 + mpsc；UI 线程只提交请求（滑杆节流可放宽到 100ms）。
- **心跳**：`app.rs` 每帧 `fetch_add` 原子计数；`platform` 看门狗线程 2s 采样，
  停摆 >5s 记 warn 并带 `last_action` 标签。

### 5.3 测试与验收
- 保留并迁移现有 23 单测到对应模块；新增：可见性状态机（纯逻辑）表驱动、
  配置迁移表、strip 布局常量、面板度量。
- 手动清单（用户真鼠标）作为集成验收：右键菜单三项、面板 9 行逐一点验、
  隐藏→打开设置、拖拽、置顶、字重/皮肤/滑杆、任务栏开关、开机启动开关、
  恢复默认、退出、`--settings`/`--reset`/`--version`/`--help`。
- 挂死压力测试：清单连跑 10 分钟 + 看门狗零告警。
- 视觉对比：150% 下卡片/面板/条与现版本截图像素对比（除预期变化）。

### 5.4 阶段
1. **P1 纯移动拆分**（零行为变化）；
2. **P2 unsafe 收敛 + 看门狗 + 写线程**；
3. **P3 strip 缓存与就绪信号化**；
4. **P4 文案/版本单源/文档**。
每阶段独立测试绿 + 部署真机冒烟。

### 5.5 不做（out of scope）
- 新功能、新皮肤、新指标；colorkey→alpha 改造；避障泛化；
- 版本 bump / commit / tag / 发布（用户规矩）；Linux GUI 对齐。

---

## 6. 待用户确认
1. 模块树与阶段划分是否认可；
2. P2 的"配置写线程"是否接受（引入微小异步延迟）；
3. 重构完成后是否一次性 commit（仍不发布）。