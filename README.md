# RDP快速连接 / rdp-quick

Windows 桌面工具，使用 Tauri v2。可分组管理 RDP 连接，在列表和图标视图之间切换，并在应用内打开远程桌面会话。

| 操作 | 方法 |
| --- | --- |
| 显示或隐藏主窗口 | 默认 Alt + Shift + R，可在设置中修改或停用 |
| 打开默认远程桌面 | Ctrl + Alt + F10 |
| 管理连接 | 在左侧选择分组，在右侧选择列表或图标视图 |
| 调整顺序 | 拖动自建分组或已保存连接旁的手柄，放到目标项前后 |
| 收起面板 | 设置中可选择在关闭或最小化时隐藏到托盘 |
| 显示、隐藏或退出 | 左键单击托盘图标切换显示状态。右键菜单可切换、连接默认项或退出 |
| 切换活动会话 | Alt + 左方向键切换到上一个，Alt + 右方向键切换到下一个 |
| 自启动 | 在设置中开启登录后启动，并选择是否静默启动。也可使用 `rdp-quick.exe --silent` 手动静默启动 |

## 连接与恢复

- 应用使用 Windows RDP ActiveX 控件。旧连接会在加载时转为内嵌连接。应用接受服务器提供的任意证书，Windows 控件负责账号认证。
- 会话页左侧按分组显示活动和离线连接。点击活动连接可切换画面，点击离线连接可发起连接。
- 会话工具栏支持在内嵌、全屏和独立窗口之间切换。关闭独立窗口会将会话嵌回主窗口。
- 全屏时远程画面铺满屏幕，右上角悬浮菜单提供退出、切换和重连操作。进入或退出全屏时，应用会按新视口尺寸适配远程分辨率。
- 点击会话工具栏的重连按钮，可用远程桌面区域的像素尺寸重新连接。分辨率调整应用于本次会话。
- 在连接编辑器中填写密码后，点击「连接」可仅使用本次输入。点击「保存」会将密码存入当前 Windows 用户的凭据管理器，并绑定该连接的地址和账号。编辑时可移除已保存的密码。
- 重启会恢复窗口位置、大小、最大化状态、所选分组和已保存连接的会话标签。打开会话视图后，有已保存密码的会话会尝试重连。其余会话可点击「重新连接」并使用 Windows 的凭据提示。

## 本机命令和配置同步

应用运行时，`rdp-quick-cli` 通过当前用户的 AF_UNIX socket 使用 `status`、`list`、`show`、`hide`、`toggle` 或 `connect [连接 ID]`。省略连接 ID 会请求连接默认项。

应用通过 AI配置管理器的本机 socket 自动登记，可在管理器后启动时接入。同步按更新时间合并已保存的连接、分组、默认连接和列表或图标视图。当前设备的密码、快捷键、窗口状态及开机启动设置保存在本机。主界面显示登记与同步结果，并可发起本应用的手动同步。

## 在 Windows 构建

需要 Rust 1.94、Visual Studio Build Tools 的 C++ 桌面组件及 Microsoft Edge WebView2 Runtime。仓库内包含共享同步库。打包使用 [Tauri v2 CLI](https://v2.tauri.app/start/prerequisites/)。

在解压的项目根目录运行：

```powershell
cargo +1.94.0 test --locked --workspace
cargo +1.94.0 run --locked -p rdp-quick
cargo +1.94.0 build --locked -p rdp-quick-cli
```

开发版顶部栏提供 WebView2 DevTools 开关。生成 Windows x64 安装包：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-windows.ps1
```

安装包位于 `target/release/bundle/nsis`。安装器在 Windows 全机安装模式下将 CLI 安装到 System32。所选语言决定桌面和开始菜单中的快捷方式名称。

`tests/ui-smoke.mjs` 使用 Playwright 和 Chromium 验证页面及 IPC 调用。托盘、快捷键、登录后自启动和 ActiveX 远程登录需要在 Windows 上验证。

## GitHub 发布

推送与应用版本一致的 `v*` 标签后，发布工作流会验证代码、构建 Windows x64 安装包并发布安装包和独立 CLI。
