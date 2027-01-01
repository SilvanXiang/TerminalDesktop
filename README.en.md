# Terminal Desktop

[中文](README.md)

Terminal Desktop (TDesk) is a lightweight desktop that runs in your terminal.

TDesk gives you familiar desktop controls on machines that have no graphical desktop or lack the resources to run one smoothly. You can also work with a remote server through SSH alone, even if it has no video output.

![Browsing files, editing code and viewing an image in Windows Terminal](screenshot.png)

With SIXEL, TDesk can display images and video in the terminal and show finer details in file thumbnails.

# Installation

Download the latest executable for your system from [Releases](https://github.com/SilvanXiang/TerminalDesktop/releases). Open a terminal in the download folder and run the command below.

| System | Download | First run |
| --- | --- | --- |
| Windows x64 | [tdesk.exe](https://github.com/SilvanXiang/TerminalDesktop/releases/latest/download/tdesk.exe) | `.\tdesk.exe` |
| macOS (Apple silicon) | [tdesk-macos-arm64](https://github.com/SilvanXiang/TerminalDesktop/releases/latest/download/tdesk-macos-arm64) | `chmod +x tdesk-macos-arm64 && ./tdesk-macos-arm64` |
| Linux x86_64 | [tdesk-linux-x86_64](https://github.com/SilvanXiang/TerminalDesktop/releases/latest/download/tdesk-linux-x86_64) | `chmod +x tdesk-linux-x86_64 && ./tdesk-linux-x86_64` |

To launch TDesk from anywhere, name the executable `tdesk` (`tdesk.exe` on Windows) and move it to a directory on your `PATH`.

# Features

Double-click a file to open it, right-click for a menu, or drag a window by its title bar. To select several files, start dragging from empty space.

Press **F6** for Quick Actions. Type `terminal` to open a shell, a filename to search open folders, or `= 12*12` to calculate a result. In the **tdesk** menu, open **Task Manager** to check processes, performance and storage, or **Settings** to change the theme, window controls and shortcuts.

| Video preview | Archives |
| --- | --- |
| ![A video playing in the terminal with a seek bar](images/video.png) | ![Creating an archive from four selected files](images/archive.png) |
| Press Space to pause or resume and click the timeline to seek. Video uses FFmpeg and audio uses ffplay. | Right-click selected files or folders and choose **Compress to…** to create a ZIP, RAR or 7z archive. Right-click an archive and choose **Extract to…** to unpack it. |

**Transfer files between your computer and a server**

Drop local files into the terminal. Check the files, host and destination folder, then click **Upload** or press **Y** to confirm. Press Enter or Esc to cancel. To bring files back, select one or more remote files, right-click **Send to my PC** and confirm. The files go to your Downloads folder.

![The Send to my PC action on studio.zip after uploading it to a remote folder](images/transfer.png)

# Work with files on a server

**Run TDesk on the server**

If TDesk is installed on the server, log in over SSH and run `tdesk`.

**Connect from your computer**

You can also install TDesk locally. The server only needs SSH and SFTP.

1. Before the first connection, run `ssh user@host` and verify the host fingerprint. For a custom port, use `ssh -p PORT user@host`.
2. Open **Remote** in the top bar. Enter `user@host` or `user@host:port` in **Address**.
3. Enter your password in **Password** or the absolute path to your local SSH private key in **Private key**. Leave the key field blank to use your default key or SSH agent. Click **Connect** to open the remote folder.

After connecting, you can keep local and remote folders side by side. Press **F7** to toggle split view and **Tab** to switch panes. Drag files or folders across and confirm the transfer. If a name is taken, skip it, choose an automatic rename or overwrite the file where supported. Open **tdesk → Transfers** to check progress or retry a failed transfer.

TDesk remembers your address and key path for next time. Choose **Remote → Local** and confirm to disconnect.

If you already use SSH keys, you can also connect from the command line.

```sh
tdesk --remote user@host
```

---

[Computerization](https://github.com/computerization) · [MIT](LICENSE) · [Third-party notices](THIRD_PARTY.txt)
