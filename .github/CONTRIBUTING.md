# Contributing to TailSync

[Open an issue](https://github.com/Fred-Ko/tailsync/issues/new/choose) to report a problem, ask for installation help, or propose a feature.

A small fix with a clear reproduction can go straight to a pull request.

For changes to the sync protocol, on-disk format, or deletion rules, describe the proposed behavior and compatibility risks in an issue first.

## Report problems safely

- Reproduce the problem with disposable folders and sample files.
- Use labels such as **Device A** and **Device B** in examples.
- Include the OS, CPU architecture, TailSync version, and release tag for each device.
- Describe the order of changes on each device, including any time spent offline.
- Remove device IDs, certificate fingerprints, hostnames, addresses, real paths, and file contents from logs and screenshots.

Never upload private keys, Tailscale credentials, a state directory, or a `.tailsync` directory.

For a suspected vulnerability, request a private reporting channel without posting technical details in a public issue.

---

## Set up a development checkout

Use a recent stable Rust toolchain with `rustfmt` and `clippy` for the sync engine and CLI.

For the desktop app, install Node.js 22, pnpm 12, and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS.

Run these commands from the repository root.

### Engine and CLI

```sh
cargo build --release --locked
cargo run --release --locked -- --help
cargo fmt --all --check
cargo clippy --release --locked --all-targets -- -D warnings
cargo test --release --locked
```

### Desktop

```sh
pnpm --dir apps/desktop install --frozen-lockfile
pnpm --dir apps/desktop format:check
pnpm --dir apps/desktop lint
pnpm --dir apps/desktop typecheck
pnpm --dir apps/desktop test
pnpm --dir apps/desktop build
cargo test --release --locked -p tailsync-desktop
```

Use a separate test account or an isolated `TAILSYNC_HOME` when starting the app locally.

Quit any existing TailSync instance first, then run `pnpm --dir apps/desktop exec tauri dev --release`.

### Browser tests

Build the frontend before running the UI suite.

```sh
pnpm --dir apps/desktop exec playwright install chromium --only-shell
pnpm --dir apps/desktop test:ui
```

The [native verification workflow](workflows/native.yml) also covers WebKit on macOS and packaging on all three platforms.

These tests use a desktop API fixture.

For native changes, also check the installed app on the affected OS.

### Installer and release packaging

Use Python 3.11 or later, a POSIX shell, ShellCheck, and `unzip`.

```sh
sh -n install.sh
shellcheck install.sh
python3 -B -m unittest discover -s .github/scripts
```

The workflow sets `TAILSYNC_RELEASE_DIR` to test the actual release files on Linux.

### Signed updates

Run the packaging tests with [Minisign](https://jedisct1.github.io/minisign/) and the desktop dependencies installed to exercise signing and tamper detection.
The tests create a temporary key pair. Contributors do not need the release signing key.

The desktop reads `TAILSYNC_BUILD_NUMBER` at compile time. A local build without this variable disables update checks.
The release workflow adds 20 to its run number to continue the existing build sequence.
It uses the result for the app, the RPM release, the Git tag, and the signed version in `latest.json`.

Keep the public verification key in [tauri.conf.json](../apps/desktop/src-tauri/tauri.conf.json).
The signing step on `main` reads `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` from GitHub Actions secrets.
Never commit signing credentials or include them in issue reports.
Changing the public key prevents existing installations from verifying releases signed with a different key.

### App icon

To change the app icon, replace [app-icon.png](../apps/desktop/app-icon.png) with a square PNG and run `pnpm --dir apps/desktop icons`.

Include the generated files under `apps/desktop/src-tauri/icons` in your change.

---

## Test the behavior you changed

| Area                 | Check                                                                            |
| -------------------- | -------------------------------------------------------------------------------- |
| Sync engine          | Normal transfer, interruption, retry, and byte-for-byte results                  |
| Deletion or recovery | Preserved files, conflicts, review decisions, and restart behavior               |
| Desktop              | Success and error states, keyboard access, narrow windows, and both UI languages |
| Packaging            | Clean install, upgrade, app launch, and CLI version on the target OS             |

Keep automated network tests on isolated fixtures or loopback connections.

For a performance claim, record the commit, OS, file count, file sizes, and start and stop conditions.

Distinguish initial transfers from repeated content already present at the destination.

A small loopback benchmark is available for checking a change locally.

```sh
cargo run --release --locked -- bench --count 256 --size 1024 --changed 4
```

## Submit a pull request

1. Keep the patch focused on one behavior.
2. Add a regression test for a bug fix and update any affected documentation.
3. Describe what changed, the platforms you verified, and anything you could not test.
4. Include screenshots for visible changes, using sample data only.

Contributions are made under the project's [Apache License 2.0](../LICENSE).
