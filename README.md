# FShell

A fast, free and open source SSH client and terminal, built with Tauri, Rust and xterm.js. No limits on tabs or saved sessions.

> Early version (0.1.1). It has been tested on Windows only. A Linux x86_64 program (cross-compiled) and an Android arm64 debug APK have been built, but neither has been run yet. GitHub Actions also builds the Linux and macOS packages on the releases page, and nobody has run those yet either.

## Features

- **Terminals**: local shell, SSH, Telnet and serial port, in tabs and split panes, drawn with WebGL
- **Remote desktop**: RDP sessions open in a tab, follow the size of the pane and can go through jump hosts. Sign-in uses NTLM only (no Kerberos), RD Gateway is not supported, and so far it has been tested only against a small test server, not a real Windows machine
- **VNC**: opens in a tab in the same way, asks a server that allows it for a size that fits the pane, and can go through jump hosts. It signs in with a VNC password or none; servers that insist on TLS or VeNCrypt are not supported. VNC itself is not encrypted. So far it has been tested only against a small test server, not a real VNC server
- **Sessions**: saved and grouped in the sidebar
- **Moving from MobaXterm**: import the SSH, SFTP, Telnet, RDP, VNC and serial sessions of a `.mxtsessions` export with their folders. Passwords are not imported, SSH gateways become jump hosts, and settings that could not be kept, such as a proxy or a start command, are listed for you to check
- **Jump hosts**: reach a server through one or more other SSH servers, each with its own user, key and remembered password
- **Type in all terminals**: one button shows every open terminal side by side and sends what you type or paste to all of them. Clear the box above a terminal to leave it out
- **Macros**: record what you type, give it a name, edit it and play it back in any terminal. Macros are kept in a plain text file, so remove any password before saving
- **Mouse copy and paste**: selecting text copies it and the right button pastes. Several lines ask first when the shell would run each one at once. In programs that use the mouse, hold `Shift` and right click to paste
- **SFTP**: browse, rename, delete, create folders, and transfer files or whole folders over the same SSH connection. The panel follows the folder of the terminal on Linux servers, or wherever the shell reports it with OSC 7. The panel sits on the right, or on the left where it shares one column with the saved sessions
- **Remote file editing**: double-click a text file to edit it and save it back to the server. FShell asks first if the file changed there in the meantime. It opens UTF-8 text up to 2 MB
- **Port forwarding**: local (`-L`), remote (`-R`) and dynamic SOCKS5 (`-D`), which can be saved with a session and opened on every connection
- **X11 forwarding**: on Windows, FShell starts an installed VcXsrv for you (see [X11 on Windows](#x11-on-windows))
- **Sign-in**: private key file, SSH agent (on Windows the OpenSSH agent or Pageant, so far tested only against a simulated agent), password or keyboard-interactive
- **Finding things**: a command palette, search in the terminal output, and a status bar
- **Languages**: English and Simplified Chinese. FShell follows the system language at first, and the button in the status bar switches it at any time
- **Safety**: passwords are kept in the system credential store, a password typed at sign-in is saved only if you tick the box and the login succeeds, and a changed host key blocks the connection

## Install

Get the files from the [releases page](https://github.com/Fwind43/FShell/releases). On Windows there are two kinds of installer:

- `setup.exe` asks whether to install for you only or for everyone on the PC. Windows may ask for administrator rights as soon as it starts, even if you then choose to install for yourself
- `.msi`, in English or Chinese, always installs for everyone and needs administrator rights

Pick one of them, since installing both ways can leave you with two copies. Sessions and settings are kept separately for each Windows user either way.

## Shortcuts

| Keys | Action |
| --- | --- |
| `Ctrl+Shift+T` | New local terminal |
| `Ctrl+Shift+W` | Close the pane |
| `Ctrl+Tab`, `Ctrl+Shift+Tab` | Next or previous tab |
| `Ctrl+Shift+D` | Split side by side |
| `Ctrl+Shift+E` | Split top and bottom |
| `Ctrl+Shift+Arrow` | Move between panes |
| `Ctrl+Shift+C` | Copy the selection |
| `Ctrl+Shift+F` | Find in the terminal |
| `Ctrl+Shift+P` | Command palette |
| `Ctrl+Shift+B` | Show or hide the sidebar |
| `Ctrl+Shift+O` | Show or hide the files panel |
| `Ctrl+=`, `Ctrl+-` | Larger or smaller terminal text, also `Ctrl` with the mouse wheel |
| `Ctrl+0` | Usual text size |

On a Mac, `Cmd+Shift` works in place of `Ctrl+Shift`, and `Cmd` in place of `Ctrl` for the text size. Switching tabs stays on `Ctrl+Tab`.

## X11 on Windows

FShell does not include an X server. Install VcXsrv (GPL-3.0) once:

```sh
winget install marha.VcXsrv
```

For a session with X11 forwarding turned on, FShell uses an X server that is already running on display 0, or starts VcXsrv. Either must be in place before you connect, otherwise reconnect the session.

VcXsrv listens on all network interfaces. Other computers on your network can reach its port, and only a random cookie keeps them out. Block it in the Windows firewall if you don't want that.

## Performance

Measured with a release build on one Windows PC with an RTX 3060, while other programs were running. MobaXterm is Professional 24.2 with its X server off, using its own SSH session.

| | FShell | MobaXterm |
| --- | --- | --- |
| From launch to a usable SSH prompt, median of 5 | 1.27 s | 3.01 s |
| Heavy output over SSH (loopback) | 23 to 28 MiB/s | 5.5 MiB/s |
| Screen stops after `Ctrl+C` during that output | 0.16 to 0.21 s | 0.38 to 0.49 s |
| Private memory, one SSH session | 292 MB | 33 MB |
| The same after printing 100,000 lines | 272 MB | 88 MB |
| Private memory, 10 SSH sessions | 471 MB | not measured |
| Size on disk | 15 MB, plus the WebView2 runtime | 84 MB |

FShell needs about nine times the memory for one session, most of it for WebView2. Each further session adds about 20 MB. FShell keeps the last 10,000 lines of each terminal, while MobaXterm was still growing at 100,000, so that row does not compare equal amounts of history.

The comparison has limits. The output figures come from separate runs on the same day, and the terminal sizes were not matched. The two programs were started into their session in different ways, and `Ctrl+C` was sent to MobaXterm as a window message instead of a key press.

## Not there yet

- A bundled X server
- Signed installers, so Windows may warn when you run them
- Tested Linux and macOS builds
- A tested Android version (the current build has SSH, saved sessions and SFTP), and any iOS version

## Build

You need Node.js, Rust 1.94 or later, and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your system.

```sh
npm ci
npm run tauri -- dev
npm run tauri -- build
```

For an Android APK you also need the Android SDK, the NDK and a JDK:

```sh
npm run tauri -- android build --ci --debug --apk --target aarch64
```

Run the tests with:

```sh
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
```

## License

[MIT](LICENSE)
