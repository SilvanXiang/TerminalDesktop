# <img src="images/mark.png" width="32" height="32" align="absmiddle" alt=""> Terminal Desktop

[English](README.en.md)

Terminal Desktop (TDesk) 是一个运行在终端里的轻量桌面。

通过 TDesk，你可以在没有安装图形界面或难以运行图形界面的设备上，获得熟悉的桌面操作体验。即使远程服务器没有视频接口，也能仅通过 SSH 进行图形化操作。

[![TDesk 1.1.0 的 About 窗口居中，四周是文件管理器、视频、图片和 Markdown 预览。点击查看无遮挡的桌面](images/desktop-about.png)](images/desktop.png)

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

<table>
  <tr><td colspan="2">双击打开文件，右键查看菜单。拖动标题栏移动窗口，从空白处拖动鼠标框选文件。</td></tr>
  <tr>
    <td width="50%" valign="top">
      <p><strong>快捷操作</strong></p>
      <p><img src="images/quick-actions.png" alt="快捷操作面板中的常用命令"></p>
      按 <kbd>F6</kbd>，输入 <code>terminal</code> 打开终端，输入文件名搜索已打开的目录，或输入 <code>= 12*12</code> 算出结果。
    </td>
    <td width="50%" valign="top">
      <p><strong>任务管理器</strong></p>
      <p><img src="images/task-manager.png" alt="任务管理器显示最近一分钟的 CPU 使用率"></p>
      在 <strong>tdesk → Task Manager</strong> 查看进程和磁盘空间。用方向键切换 CPU、内存、网络和磁盘读写曲线。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <p><strong>视频预览</strong></p>
      <p><img src="images/video.png" alt="终端内的视频画面和播放进度条"></p>
      按空格暂停或继续播放，点击进度条跳转。播放视频需要 FFmpeg，声音由 ffplay 播放。
    </td>
    <td width="50%" valign="top">
      <p><strong>压缩与解压</strong></p>
      <p><img src="images/archive.png" alt="从四个选中的文件创建压缩包"></p>
      选中文件或文件夹，右键点 <strong>Compress to…</strong> 创建 ZIP、RAR 或 7z 压缩包。右键点压缩包，选择 <strong>Extract to…</strong> 解压。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <p><strong>文件传输</strong></p>
      <p><img src="images/transfer.png" alt="右键选择 Send to my PC 将远程文件下载到本机"></p>
      按 <kbd>F7</kbd> 分屏，在本地和远程目录间拖放文件或文件夹。也可以直接把文件拖进终端，核对目标后点 <strong>Upload</strong>。右键选 <strong>Send to my PC</strong>，把远程文件存到本机的下载文件夹。
    </td>
    <td width="50%" valign="top">
      <p><strong>外观与快捷键</strong></p>
      <p><img src="images/appearance.png" alt="设置中的主题、窗口按钮位置和边框选项"></p>
      在 <strong>tdesk → Settings</strong> 切换六套配色，选择圆角或方角，把窗口按钮放在左侧或右侧。进入 <strong>Shortcuts</strong> 调整功能键，或按 <kbd>Ctrl</kbd> + <kbd>F</kbd> 搜索设置。
    </td>
  </tr>
</table>

# 管理服务器上的文件

**在服务器上运行 TDesk**

如果服务器上已安装 TDesk，用 SSH 登录后直接运行 `tdesk` 即可。

**从本机连接服务器**

如果只在本机安装 TDesk，服务器只需提供 SSH 和 SFTP 服务。

1. 首次连接时，用 `ssh user@host` 核对服务器的主机指纹。若使用自定义端口，运行 `ssh -p 端口 user@host`。
2. 启动 TDesk，点击顶栏的 **Remote**，在 **Address** 中填入 `user@host` 或 `user@host:端口`。
3. 在 **Password** 中输入密码，或在 **Private key** 中填写本机 SSH 私钥的绝对路径。使用默认密钥或 SSH Agent 时可以留空。点击 **Connect**，文件管理器就会打开远程目录。

分屏时按 <kbd>Tab</kbd> 切换左右两栏。传输前会提示你确认目标目录。遇到同名文件时，可以跳过、自动改名，或在支持时覆盖。点击 **tdesk → Transfers** 查看进度或重试失败的任务。

TDesk 会记住上次连接的地址和私钥路径。点击 **Remote → Local** 并确认即可断开连接。

已配置好 SSH 密钥时，也可以直接从命令行连接。

```sh
tdesk --remote user@host
```

---

[Computerization](https://github.com/computerization) · [MIT](LICENSE) · [第三方许可](THIRD_PARTY.txt)
