<div align="center">

<img src="../apps/desktop/src-tauri/icons/128x128@2x.png" alt="TailSync's red origami chameleon" width="112" height="112">

# TailSync

**Private folder sync for your Tailscale devices.**

[Download](https://github.com/Fred-Ko/tailsync/releases/latest) · [Update](#update-tailsync) · [First sync](#sync-your-first-folder) · [CLI](#command-line) · [Contribute](CONTRIBUTING.md)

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

To update both the desktop app and the CLI, quit TailSync from the tray or menu bar and run the same command again.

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

## Update TailSync

1. Click the settings gear, open **About**, and choose **Check for updates**.
2. Compare the installed and available build numbers. Two builds can share the same version number.
3. Select **Install update**, then **Install and restart** when you are ready to pause syncing.

TailSync verifies the downloaded app and its build number before stopping the sync engine.
It restarts after installation. A system-wide Linux installation may require administrator approval.

For automatic updates, open **Settings → About** on each device.

- **Check for updates at startup and daily** shows a new build when one is available. You decide when to install it.
- **Install updates automatically** also enables these checks. Close the window and leave TailSync running in the menu bar or system tray. After 30 seconds without scans or transfers, TailSync downloads the update, verifies its signature, installs it, and restarts. Opening the window or resuming a transfer during the download postpones installation.

Both options are off on a fresh install. If you previously enabled automatic checks, TailSync keeps asking before it installs an update. Finish any edits or theme preview before closing the window.

**Missing the update button?** In-app updates start with build 19.
If you use build 18 or earlier, install the [latest release](https://github.com/Fred-Ko/tailsync/releases/latest) once using the instructions above.
In-app updates cover the desktop app. Use the installer or the CLI ZIP for the command-line tools.

## Change the theme

Open **Settings → General → Appearance** and choose **Amber dark**, **Slate dark**, **Light**, or **System**.
Preview the change in place, then choose **Apply** to save it on this device or **Cancel** to keep the previous theme.

---

## Sync your first folder

Install TailSync and sign in to Tailscale on both devices.

Check that both devices can reach each other on your tailnet using TailSync's default TCP port `7445`.

TailSync follows the system language by default, using Korean on Korean systems and English everywhere else.

Open **Settings → General → Language** to choose **English**, **한국어**, or **System language**.
You can also open settings with `⌘,` on macOS or `Ctrl+,` on Windows and Linux.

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
