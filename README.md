# FShell

A fast, free and open source SSH client and terminal, built with Tauri, Rust and xterm.js. No limits on tabs or saved sessions.

> Early version (0.1.0). It has been tested on Windows only. The code is written to be portable, but Linux and macOS are untested.

## Features

- **Terminals**: local shell, SSH and serial port, in tabs and split panes, drawn with WebGL
- **Sessions**: saved and grouped in the sidebar
- **SFTP**: browse, upload, download, rename, delete and create folders over the same SSH connection
- **Port forwarding**: local (`-L`), remote (`-R`) and dynamic SOCKS5 (`-D`)
- **X11 forwarding**: to an X server that you run yourself, such as VcXsrv (so far tested only against a simulated X server)
- **Sign-in**: password, keyboard-interactive or a private key file
- **Safety**: passwords are kept in the system credential store, and a changed host key blocks the connection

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
| `Ctrl+Shift+B` | Show or hide the sidebar |
| `Ctrl+Shift+O` | Show or hide the files panel |

## Performance

Measured with a release build on one Windows PC with an RTX 3060, while other programs were running:

| | Result |
| --- | --- |
| Executable size | 15 MB |
| Warm start to first paint | 1.2 to 1.4 s |
| Private memory, one local tab | 270 to 310 MB, most of it WebView2, plus the shell |
| Printing 100 MiB over SSH (loopback) | 21 to 27 MiB/s |
| Screen stops after `Ctrl+C` during that output | 0.16 to 0.24 s |

## Not there yet

- Transferring whole folders
- Saving port forwards with a session
- SSH agent sign-in
- A bundled X server
- Mobile versions

## Build

You need Node.js, Rust 1.94 or later, and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your system.

```sh
npm ci
npm run tauri -- dev
npm run tauri -- build
```

Run the tests with:

```sh
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
```

## License

[MIT](LICENSE)
