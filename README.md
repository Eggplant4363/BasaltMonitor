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
- 卡片齿轮图标 / 右键卡片：弹出统一面板（快捷动作与设置同处一块浮层，卡片原位不动）
- 面板内容：置顶、重置位置、服务地址、字体大小（10–28 pt，卡片同步缩放）、深色 / 浅色皮肤、恢复默认、退出，改动即时生效
- 随系统自启（各平台配置见下文）
- 单实例锁，防止多开重叠

## 构建

依赖 Rust 工具链（rustc 1.75+）：

```sh
cargo build --release    # 编译出 target/release/basalt-monitor（Windows 下为 .exe）
cargo install --path .   # 安装到 ~/.cargo/bin
```

Release 构建已开启 `opt-level = "z"`、LTO、`strip`，产物体积约 4 MB。

### Windows 安装包

用 NSIS 脚本 `packaging/nsis-installer.nsi` 生成 setup.exe（按用户安装、免管理员）：

```powershell
makensis packaging\nsis-installer.nsi   # 产物: dist\BasaltMonitor-<版本>-setup.exe
```

## 使用

```sh
basalt-monitor              # 启动
basalt-monitor --reset      # 清除保存的窗口位置与置顶状态
basalt-monitor --version    # 打印版本号
```

配置文件（窗口位置、置顶状态、服务地址、字体大小、皮肤；单实例锁文件同目录）：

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

fonts/noto-sc.ttf is a ~23 KB subset of Noto Sans SC covering every CJK
string in src/main.rs. egui renders missing glyphs as tofu, so after adding
Chinese UI text regenerate the subset:

    python scripts/make_font_subset.py <NotoSansSC-Regular.otf>

(full font: notofonts/noto-cjk, Sans/SubsetOTF/SC).
