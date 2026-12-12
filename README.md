# Basalt HUD

Basalt 的 prefill / decode 吞吐悬浮小组件（C + GTK3）。

每秒读取一次 Basalt 服务的 `http://127.0.0.1:8080/metrics`（JSON 快照），
在桌面右上角画一张置顶小卡片，显示当前 prefill（PP）和 decode（TG）速率、
引擎状态、模型名、GPU 占用与温度。

取数规则与 Basalt 控制台 Speed 面板一致：

- **PP**：正在读提示词时取 `live.prefill_tok_s_mean`；否则取最近一次真正读了
  ≥ 512 个新 token 的请求的读取速率。
- **TG**：正在生成时取 `live.tok_s`；否则取最近一次已完成请求的 `decode_tok_s`。

## 功能

- 置顶开关、鼠标拖动，窗口位置与置顶状态持久化
- Wayland 会话下自动改用 Xwayland（`GDK_BACKEND=x11`），恢复拖动与置顶
- 随系统自启（`/etc/xdg/autostart/basalt-hud.desktop`）

## 构建

依赖系统自带的 GTK3、cairo、pango：

```sh
make            # 编译出 basalt-hud
sudo make install   # 安装到 /usr/local/bin
```

## 打包 deb

```sh
./build-deb.sh
```

## 使用

```sh
basalt-hud              # 启动
basalt-hud --reset      # 清除保存的窗口位置与置顶状态
basalt-hud --version    # 打印版本号
```

详见 `man basalt-hud`。

## 许可

MIT，见 [copyright](copyright)。
