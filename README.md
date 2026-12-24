# RDP快速连接 / rdp-quick

Windows 桌面工具，使用 Tauri v2。可分组管理 RDP 连接，在列表和图标视图之间切换，并在应用内打开远程桌面会话。

| 操作 | 方法 |
| --- | --- |
| 显示或隐藏主窗口 | 默认 Alt + Shift + R，可在设置中修改或停用 |
| 打开默认远程桌面 | Ctrl + Alt + F10 |
| 管理连接 | 在左侧选择分组，在右侧选择列表或图标视图 |
| 调整顺序 | 拖动自建分组的名称或手柄，或拖动已保存连接旁的手柄 |
| 调整边栏宽度 | 拖动边栏右侧的分隔线，松手后保存宽度 |
| 快速打开连接 | 按 Ctrl + P 搜索，使用方向键选择并按 Enter 连接 |
| 收起面板 | 设置中可选择在关闭或最小化时隐藏到托盘 |
| 显示、隐藏或退出 | 左键单击托盘图标切换显示状态。右键菜单可切换、连接默认项或退出 |
| 切换活动会话 | Alt + 左方向键切换到上一个，Alt + 右方向键切换到下一个 |
| 自启动 | 在设置中开启登录后启动，并选择是否静默启动。也可使用 `rdp-quick.exe --silent` 手动静默启动 |

## 连接与恢复

- 应用使用 Windows RDP ActiveX 控件。旧连接会在加载时转为内嵌连接。应用接受服务器提供的任意证书，Windows 控件负责账号认证。
- 会话页左侧以树形结构按分组显示连接。可展开或收起分组，点击连接可切换会话或发起连接，点击关闭图标可结束对应会话。
- 连接默认启用剪贴板和所有磁盘重定向。可在连接编辑器中分别设置剪贴板、打印机、智能卡及磁盘重定向。
- 新建和批量添加的连接默认使用 16 位色深。连接编辑器可调整缩放比例、色深和分辨率。分辨率留空时采用应用设置中的默认值，初始为 `1366 × 768`。
- 如果某条连接显示已连接但远程画面全黑，可在该连接的显示设置中选择 16 位色深后重新连接。
- 连接卡片和会话工具栏提供「使用 MSTSC 打开」。连接文件默认请求共享剪贴板和所有本地磁盘。若 Windows 显示安全提示，请核对远程计算机并勾选要共享的资源。
- MSTSC 因 TLS 握手失败退出时，应用会提示检查 RDP 证书。请在服务器上配置 Windows 信任的证书，并使用与证书名称匹配的连接地址。
- 会话工具栏支持在内嵌、全屏和独立窗口之间切换。关闭独立窗口会将会话嵌回主窗口。
- 全屏时远程画面铺满屏幕，右上角悬浮菜单提供退出、切换和重连操作。进入或退出全屏时，应用会按新视口尺寸适配远程分辨率。
- 会话工具栏的重连按钮按远程桌面区域的像素尺寸重新连接。重连时复用匹配该连接的已保存密码；本次输入的密码只在当前会话期间复用。
- 主窗口、独立窗口和全屏菜单均提供分辨率切换。选择尺寸后，当前会话会立即重连。已保存的连接会记录所选尺寸，供下次连接使用。
- 在连接编辑器中填写用户名和 RDP 密码，点击「保存并连接」即可保存凭据并登录。后续连接和重连会自动读取当前 Windows 用户凭据管理器中与该连接地址和账号绑定的密码。点击「连接」可仅在当前会话使用新输入的密码。
- 重启会恢复窗口位置、大小、最大化状态、所选分组和已保存连接的会话标签。打开会话视图后，有已保存密码的会话会尝试重连。其余会话可点击「重新连接」并使用 Windows 的凭据提示。

## SSH 连接

- 连接编辑器可设置 SSH 端口和用户名。端口默认是 `22`。SSH 使用该连接的主机地址，用户名留空时沿用连接账号。
- 可填写 SSH 私钥或 OpenSSH 用户证书的路径，也可保存 SSH 密码。留空时使用本机 OpenSSH 配置、SSH agent 和默认密钥。
- 点击连接卡片上的「SSH 连接」会在 Windows 默认终端中启动系统 OpenSSH。SSH 密码由 Windows 凭据管理器保管。

## 批量管理

- 「批量添加」接受每行一个 `rdp://用户名:密码@主机[:端口]` 地址。省略端口时使用 `3389`。用户名和密码中的 URL 分隔符可用百分号编码。
- 使用连接卡片上的删除按钮可删除单项。使用「批量删除」选择多项后确认删除。
- 导入和导出使用 JSON 文件。导入会合并同名分组，保留已有连接。文件只含便携配置，密码由本机 Windows 凭据管理器保管。

## 本机命令和配置同步

应用运行时，`rdp-quick-cli` 通过当前用户的 AF_UNIX socket 管理窗口、分组和连接。命令使用连接或分组的 ID 或名称，成功时输出 JSON。

```powershell
rdp-quick-cli group add "工作"
rdp-quick-cli connection add "云桌面" desktop.example.com --group "工作" --user operator
rdp-quick-cli connection edit "云桌面" --color-depth 16 --ssh-port 2222
rdp-quick-cli connection default "云桌面"
rdp-quick-cli connect
rdp-quick-cli connect "云桌面" --via ssh
```

`group --help` 和 `connection --help` 列出查询、修改、移动和删除操作。使用 `connect --via mstsc` 可切换到 Windows 远程桌面客户端。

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
