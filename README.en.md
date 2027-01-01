# <img src="images/mark.png" width="32" height="32" align="absmiddle" alt=""> Terminal Desktop

[中文](README.md)

Terminal Desktop (TDesk) is a lightweight desktop that runs in your terminal.

TDesk gives you familiar desktop controls on machines that have no graphical desktop or lack the resources to run one smoothly. You can also work with a remote server through SSH alone, even if it has no video output.

[![TDesk 1.1.0 with About centered over Files, video, an image and Markdown. Click to see the desktop without the dialog](images/desktop-about.png)](images/desktop.png)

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

<table>
  <tr><td colspan="2">Double-click a file to open it or right-click for a menu. Drag a title bar to move a window. Drag from empty space to select multiple files.</td></tr>
  <tr>
    <td width="50%" valign="top">
      <p><strong>Quick Actions</strong></p>
      <p><img src="images/quick-actions.png" alt="The Quick Actions command list"></p>
      Press <kbd>F6</kbd> and type <code>terminal</code> to open a shell, a filename to search open folders, or <code>= 12*12</code> to calculate a result.
    </td>
    <td width="50%" valign="top">
      <p><strong>Task Manager</strong></p>
      <p><img src="images/task-manager.png" alt="CPU usage over the last minute"></p>
      Open <strong>tdesk → Task Manager</strong> to check processes and disk space. Use the arrow keys to switch between CPU, memory, network and disk activity graphs.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <p><strong>Video preview</strong></p>
      <p><img src="images/video.png" alt="A video playing in the terminal with a seek bar"></p>
      Press Space to pause or resume. Click the timeline to seek. Video playback uses FFmpeg and audio uses ffplay.
    </td>
    <td width="50%" valign="top">
      <p><strong>Archives</strong></p>
      <p><img src="images/archive.png" alt="Creating an archive from four selected files"></p>
      Right-click files or folders and choose <strong>Compress to…</strong> to create a ZIP, RAR or 7z archive. To unpack an archive, right-click it and choose <strong>Extract to…</strong>.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <p><strong>Split view and transfers</strong></p>
      <p><img src="images/transfer.png" alt="Send to my PC in the context menu of a remote file"></p>
      Press <kbd>F7</kbd> to drag files between local and remote panes. You can also drop files into the terminal, check the destination and click <strong>Upload</strong>. Right-click remote files and choose <strong>Send to my PC</strong> to save them to Downloads.
    </td>
    <td width="50%" valign="top">
      <p><strong>Appearance and shortcuts</strong></p>
      <p><img src="images/appearance.png" alt="Theme, window controls and corner settings"></p>
      Open <strong>tdesk → Settings</strong> to choose from six themes, move window controls to either side or switch between rounded and square corners. Choose <strong>Shortcuts</strong> to reassign function keys. Press <kbd>Ctrl</kbd> + <kbd>F</kbd> to search settings.
    </td>
  </tr>
</table>

# Work with files on a server

**Run TDesk on the server**

If TDesk is installed on the server, log in over SSH and run `tdesk`.

**Connect from your computer**

You can also install TDesk locally. The server only needs SSH and SFTP.

1. Before the first connection, run `ssh user@host` and verify the host fingerprint. For a custom port, use `ssh -p PORT user@host`.
2. Open **Remote** in the top bar. Enter `user@host` or `user@host:port` in **Address**.
3. Enter your password in **Password** or the absolute path to your local SSH private key in **Private key**. Leave the key field blank to use your default key or SSH agent. Click **Connect** to open the remote folder.

In split view, press <kbd>Tab</kbd> to switch panes. Confirm the destination before the transfer starts. If a name is taken, skip it, choose an automatic rename or overwrite the file where supported. Open **tdesk → Transfers** to check progress or retry a failed transfer.

TDesk remembers your address and key path for next time. Choose **Remote → Local** and confirm to disconnect.

If you already use SSH keys, you can also connect from the command line.

```sh
tdesk --remote user@host
```

---

[Computerization](https://github.com/computerization) · [MIT](LICENSE) · [Third-party notices](THIRD_PARTY.txt)
