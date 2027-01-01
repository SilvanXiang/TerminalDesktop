# Terminal Desktop

[English](README.en.md)

Terminal Desktop (TDesk) 是一个运行在终端里的轻量桌面。

通过 TDesk，你可以在没有安装图形界面或难以运行图形界面的设备上，获得熟悉的桌面操作体验。即使远程服务器没有视频接口，也能仅通过 SSH 进行图形化操作。

![在 Windows Terminal 中同时浏览文件、编辑代码和查看图片](screenshot.png)

通过 SIXEL，TDesk 可以在终端里显示图片、播放视频，还能呈现更细腻的界面和文件缩略图。

# 安装

从 [Releases](https://github.com/SilvanXiang/TerminalDesktop/releases) 下载适合你系统的最新版可执行文件，在下载目录打开终端，运行对应的命令即可。

| 系统 | 下载 | 首次运行 |
| --- | --- | --- |
| Windows x64 | [tdesk.exe](https://github.com/SilvanXiang/TerminalDesktop/releases/latest/download/tdesk.exe) | `.\tdesk.exe` |
| macOS（Apple 芯片） | [tdesk-macos-arm64](https://github.com/SilvanXiang/TerminalDesktop/releases/latest/download/tdesk-macos-arm64) | `chmod +x tdesk-macos-arm64 && ./tdesk-macos-arm64` |
| Linux x86_64 | [tdesk-linux-x86_64](https://github.com/SilvanXiang/TerminalDesktop/releases/latest/download/tdesk-linux-x86_64) | `chmod +x tdesk-linux-x86_64 && ./tdesk-linux-x86_64` |

把可执行文件命名为 `tdesk`（Windows 下为 `tdesk.exe`），放到 `PATH` 中的任一目录，以后就能直接输入 `tdesk` 启动。

# 功能

TDesk 的基本操作和常见的桌面环境一样。双击打开文件，右键呼出菜单，拖动标题栏移动窗口，从空白处拖动鼠标可以框选多个文件。

按 **F6** 打开快捷操作。输入 `terminal` 打开 Shell，输入文件名在已打开的目录中查找，或输入 `= 12*12` 算出结果。点击左上角的 **tdesk**，可以在 **Task Manager** 查看进程、性能和磁盘空间，在 **Settings** 修改主题、窗口样式和快捷键。

| 视频预览 | 压缩与解压 |
| --- | --- |
| ![在终端中预览视频，进度条显示播放位置](images/video.png) | ![选中四个文件，选择 ZIP、RAR 或 7z 格式](images/archive.png) |
| 按空格暂停或继续播放，点击进度条跳转。视频解码需要 FFmpeg，声音由 ffplay 播放。 | 选中文件或文件夹，右键点 **Compress to…** 创建 ZIP、RAR 或 7z 压缩包。右键点压缩包，选择 **Extract to…** 解压。 |

**拖拽上传与右键回传**

把本地文件拖进终端，核对文件、目标主机和远程目录后，点击 **Upload** 或按 **Y** 确认上传。按回车或 Esc 取消。要把文件传回本机，选中一个或多个文件，右键点 **Send to my PC**，确认后即可在系统的下载文件夹里找到它们。

![将 studio.zip 上传到远程目录后，右键选择 Send to my PC](images/transfer.png)

# 管理服务器上的文件

**在服务器上运行 TDesk**

如果服务器上已安装 TDesk，用 SSH 登录后直接运行 `tdesk` 即可。

**从本机连接服务器**

如果只在本机安装 TDesk，服务器只需提供 SSH 和 SFTP 服务。

1. 首次连接时，用 `ssh user@host` 核对服务器的主机指纹。若使用自定义端口，运行 `ssh -p 端口 user@host`。
2. 启动 TDesk，点击顶栏的 **Remote**，在 **Address** 中填入 `user@host` 或 `user@host:端口`。
3. 在 **Password** 中输入密码，或在 **Private key** 中填写本机 SSH 私钥的绝对路径。使用默认密钥或 SSH Agent 时可以留空。点击 **Connect**，文件管理器就会打开远程目录。

连接后，本地和远程目录可以并排打开。按 **F7** 切换分屏，按 **Tab** 切换左右两栏。把文件或文件夹拖到另一栏，再确认传输。同名时可以跳过、自动改名，或在支持时覆盖文件。点击 **tdesk → Transfers** 查看进度或重试失败的任务。

TDesk 会记住上次连接的地址和私钥路径。点击 **Remote → Local** 并确认即可断开连接。

已配置好 SSH 密钥时，也可以直接从命令行连接。

```sh
tdesk --remote user@host
```

---

[Computerization](https://github.com/computerization) · [MIT](LICENSE) · [第三方许可](THIRD_PARTY.txt)
