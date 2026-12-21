# Basalt Monitor

Basalt 的 prefill / decode 吞吐悬浮小组件，跨平台版本（Windows / Linux / macOS）。

每秒读取一次 Basalt 服务的 `http://127.0.0.1:8080/metrics`（JSON 快照），
在桌面右上角画一张置顶小卡片，显示当前 prefill（PP）和 decode（TG）速率、
引擎状态、模型名、GPU 占用与温度。

取数规则与 Basalt 控制台 Speed 面板一致：

- **PP**：正在读提示词时取 `live.prefill_tok_s_mean`；否则取最近一次真正读了
  ≥ 512 个新 token 的请求的读取速率。
- **TG**：正在生成时取 `live.tok_s`；否则取最近一次已完成请求的 `decode_tok_s`。

实际读取的 `/metrics` 字段为扁平结构：`live`（`state` / `model` / `phase` /
`prefill_tok_s_mean` / `tok_s`）、`engine.model`（模型名优先取它，其次
`live.model`）、`requests[]`（`prompt_tokens` / `reused` / `prompt_ms` /
`decode_tok_s`，按列表顺序取首个命中）、`hardware.gpus[]`（`util` / `temp`，
取第一块 GPU）。

## 功能

- 置顶开关、鼠标拖动，窗口位置与置顶状态持久化
- 卡片齿轮图标 / 右键卡片 / F2 / 托盘菜单：弹出统一面板（快捷动作与设置同处一块浮层，卡片原位不动）
- 面板内容：置顶、重置位置、服务地址、字体大小（10–28 pt，卡片同步缩放）、字重（常规 / 中等 / 加粗）、皮肤（深色 / 浅色 / 跟随系统）、开机启动、任务栏条、主窗口显隐、恢复默认、退出，改动即时生效
- 系统托盘：右键图标弹出菜单（打开设置 / 显示或隐藏悬浮窗 / 退出），双击图标打开设置面板；系统主题切换时「跟随系统」皮肤自动刷新
- 键盘：Esc 关闭面板（面板未开时退出程序），F2 切换面板；面板打开时左右方向键微调字体
- Windows 任务栏条：在任务栏空白处实时显示 PP / TG 速率（设置面板中开关）
- 随系统自启（各平台配置见下文）
- 单实例锁，防止多开重叠

## 架构

单二进制、五层单向依赖（图见 [docs/architecture.drawio](docs/architecture.drawio)，两页：模块架构 / 线程与数据流）：

```
src/main.rs      引导：CLI、单实例锁、panic hook、watchdog、poller 线程、run_native
src/app.rs       App 编排与 update 循环；HUD 显隐唯一 setter set_vis_hidden
src/config.rs    Config 读写与迁移；ConfigWriter 写盘线程（UI 线程零文件 IO）
src/metrics.rs   /metrics 抓取与 summarize（纯逻辑，单测覆盖）
src/layout.rs    共享布局常量与纯度量函数（单测覆盖）
src/theme.rs     Palette / Visuals 派生
src/ui/{card,panel,widgets}.rs   egui 表面与控件（只画与收输入）
src/platform/win/{tray,strip,native,single_instance,autostart}.rs   全部 Win32/unsafe 收敛处
src/platform/unix.rs   非 Windows 编译桩
```

线程模型与不变量：

- UI 线程是 Win32 消息泵唯一主人；托盘菜单与任务栏条窗口消息都在其上派发；
- poller（1s HTTP）、strip（1s timer）、config writer、watchdog（2s 采样主循环心跳，停摆 >5s 记 warn）各自独立线程，只经 channel / `Arc<Mutex<…>>` 通信；
- HUD 显隐只有一个 setter（Win32 `ShowWindow` + egui 命令 + 配置原子应用），杜绝状态镜像失同步；
- strip 的 DPI scale 每 tick 实时查 `GetDpiForMonitor`（进程感知上下文启动即锁定，不可信 `GetDpiForSystem` 的运行时值）；
- 测试门槛：`cargo test` 全绿（当前 68），release 构建零警告。

## 构建

依赖 Rust 工具链（rustc 1.75+）：

```sh
cargo build --release    # 编译出 target/release/basalt-monitor（Windows 下为 .exe）
cargo install --path .   # 安装到 ~/.cargo/bin
```

Release 构建已开启 `opt-level = "z"`、LTO、`strip`，产物体积约 5 MB
（`panic = "unwind"`：轮询线程的 panic 隔离依赖 unwind 策略，abort 下
`catch_unwind` 形同虚设）。

### Windows 安装包

用 NSIS 脚本 `packaging/nsis-installer.nsi` 生成 setup.exe（按用户安装、免管理员）：

```powershell
pwsh packaging\make-installer.ps1   # 版本号自动取自 Cargo.toml
# 产物: dist\BasaltMonitor-<版本>-setup.exe
# 手动构建（使用 nsi 内默认版本）：makensis packaging\nsis-installer.nsi
```

## 使用

```sh
basalt-monitor              # 启动
basalt-monitor --settings   # 启动时直接打开设置面板（测试/排障用）
basalt-monitor --reset      # 清除保存的配置（位置、置顶、服务地址、字体、字重、皮肤、开机启动、任务栏、主窗口）
basalt-monitor --version    # 打印版本号
basalt-monitor --help       # 显示帮助
```

配置文件（窗口位置、置顶状态、服务地址、字体大小、字重、皮肤、开机启动、任务栏条、主窗口显隐；单实例锁文件同目录）：

- Windows：`%APPDATA%\basalt-monitor.json`
- Linux：`~/.config/basalt-monitor.json`
- macOS：`~/Library/Application Support/basalt-monitor.json`

运行日志（启动、配置写入、字体调整、轮询失败、退出、panic）在配置目录的子目录下：
`<配置目录>/basalt-monitor/basalt-monitor.log`，超过 1 MiB 轮转为 `.log.old`。

## 随系统自启

### Linux

将 `packaging/basalt-monitor.desktop` 复制到 `~/.config/autostart/`：

```sh
mkdir -p ~/.config/autostart
cp packaging/basalt-monitor.desktop ~/.config/autostart/
```

### Windows

运行 `packaging/install-autostart.ps1`（以当前用户权限）：

```powershell
powershell -ExecutionPolicy Bypass -File packaging\install-autostart.ps1
```

或手动在「任务计划程序」里添加登录时触发任务，指向 `basalt-monitor.exe`。

### macOS

将 `packaging/com.basalt.monitor.plist` 复制到 `~/Library/LaunchAgents/` 并加载：

```sh
cp packaging/com.basalt.monitor.plist ~/Library/LaunchAgents/
launchctl load ~/Library/LaunchAgents/com.basalt.monitor.plist
```

## 许可

MIT，见 [LICENSE](LICENSE)。


## Font subset maintenance

The app bundles three ~36 KB subsets of Noto Sans SC —
`fonts/noto-sc-{400,500,700}.ttf` (Regular / Medium / Bold) — covering every
non-ASCII character in src/main.rs (CJK ideographs **and** UI punctuation
such as the em-dash the card shows for unknown rates). egui renders missing
glyphs as tofu, so after adding Chinese UI text regenerate all three:

    pwsh packaging/make-font.ps1 -SourceDir <dir-with-NotoSansSC-{Regular,Medium,Bold}.otf>

The script subsets each weight, regenerates `packaging/font_chars.txt` and
runs `packaging/verify_font.py` (hard-fails on any drift between source,
chars file and font cmaps). Full source fonts: notofonts/noto-cjk,
Sans/OTF/SimplifiedChinese. Individual steps:

    python scripts/make_font_subset.py <NotoSansSC-Regular.otf> 400   # one weight
    python scripts/make_font_subset.py --chars-only                 # chars file only
    python packaging/verify_font.py                                 # verify only
