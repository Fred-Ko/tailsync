<div align="center">

<img src="../apps/desktop/src-tauri/icons/128x128@2x.png" alt="TailSync's red origami chameleon" width="112" height="112">

# TailSync

**Private folder sync for your Tailscale devices.**

[Download](https://github.com/Fred-Ko/tailsync/releases/latest) · [First sync](#sync-your-first-folder) · [CLI](#command-line) · [Contribute](CONTRIBUTING.md)

[![Build and tests][ci-badge]][ci] [![License][license-badge]](../LICENSE)

</div>

Edit a project on your laptop and pick it up on your workstation.

TailSync watches the folders you choose and syncs changes across macOS, Windows, and Linux over your existing [Tailscale](https://tailscale.com/) network.

There's no separate TailSync account or storage server to set up.

- **Control each share.** Sync both ways, or send from one device to a receive-only folder on another.
- **Reuse existing data.** TailSync can rebuild duplicate files from local content and resume interrupted transfers.
- **Review changes.** Inspect large deletions before they propagate, compare conflicts, and restore archived versions.

## Install

### macOS and Linux

```sh
curl -fsSL https://github.com/Fred-Ko/tailsync/releases/latest/download/install.sh | sh
```

The [installer](../install.sh) verifies the download against `SHA256SUMS` and installs the desktop app and CLI for the current user.

No GitHub login or administrator access is required.

Quit TailSync from the tray or menu bar and run the same command to update.

### Windows and manual downloads

Choose an installer from the [latest release](https://github.com/Fred-Ko/tailsync/releases/latest).

| System    | Architecture            | Download                 |
| --------- | ----------------------- | ------------------------ |
| macOS 14+ | Apple Silicon and Intel | Universal DMG or app ZIP |
| Windows   | x64 or ARM64            | Matching `setup.exe`     |
| Linux     | x86_64                  | AppImage, RPM, or DEB    |

Releases marked `-rc` are release candidates, including those labeled **Latest** on GitHub.

Mac builds use ad hoc signing and have no Apple Developer ID signature or notarization.

<details>
<summary>Installer options and locations</summary>

Replace the final `sh` in the command above to choose what to install.

| Install                            | End the command with  |
| ---------------------------------- | --------------------- |
| Desktop app only                   | `sh -s -- --desktop`  |
| CLI only                           | `sh -s -- --cli`      |
| Linux AppImage                     | `sh -s -- --appimage` |
| Linux RPM                          | `sh -s -- --rpm`      |
| Linux DEB                          | `sh -s -- --deb`      |
| Only if the latest build is stable | `sh -s -- --stable`   |

- **macOS** places the app in `~/Applications/TailSync.app`.
- **Linux** selects an available format and registers TailSync in the application menu.
- **RPM and DEB** packages require GTK 3, WebKitGTK 4.1, and GStreamer.
- Use your system package manager if you need to install these dependencies.
- **Linux ARM** is currently unsupported.

</details>

---

## Sync your first folder

Install TailSync and sign in to Tailscale on both devices.

Check that both devices can reach each other on your tailnet using TailSync's default TCP port `7445`.

TailSync follows the system language by default, using Korean on Korean systems and English everywhere else.

Press `⌘,` on macOS or `Ctrl+,` on Windows and Linux to choose **English**, **한국어**, or **System language** in the first dropdown.

1. **On the first device**, choose **Add folder**, select an empty test folder, and give it a name.
2. Open **Share folder**, pick the other device, and choose **Read remote fingerprint**.
3. Compare all 64 characters with **My fingerprint** on the other device, then choose **Send request** if they match.
4. **On the second device**, open **Incoming requests**, verify the sender's fingerprint, choose an empty destination, and select **Accept share**.
5. Create `hello.txt` in the first folder and check that it appears on the second device.

Closing the window leaves sync running in the background.

### Before using important files

- Keep an independent backup. Deletions can propagate to other devices.
- Large deletions require review by default. Ordinary deletions can still sync automatically.
- Leave the hidden `.tailsync` directory in place. It holds sync state, partial transfers, and archived versions.
- Version history covers files replaced or deleted by incoming changes and conflict copies. It does not capture every local save.

---

## Command line

The desktop app and CLI share the same per-user state.

With the app running, inspect your devices and sync status on macOS or Linux.

```sh
~/.local/bin/tailsync devices
~/.local/bin/tailsync status
```

Run `tailsync --help` for the full command list if `~/.local/bin` is on your `PATH`.

## Contribute

See the [contributing guide](CONTRIBUTING.md) for setup, testing, and safe reproduction steps.

[Report a problem or suggest a feature](https://github.com/Fred-Ko/tailsync/issues/new/choose) using fictional file names and device labels.

## License

TailSync is licensed under the [Apache License, Version 2.0](../LICENSE).

TailSync is an independent project and is not affiliated with Tailscale Inc.

[ci]: https://github.com/Fred-Ko/tailsync/actions/workflows/native.yml
[ci-badge]: https://github.com/Fred-Ko/tailsync/actions/workflows/native.yml/badge.svg?branch=main
[license-badge]: https://img.shields.io/badge/license-Apache--2.0-blue
