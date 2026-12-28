import hashlib
import io
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

from package_release import package, read_version


class ReleasePackaging(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.inputs = self.root / "artifacts"
        self.output = self.root / "release"
        self.manifests = (
            "apps/desktop/package.json",
            "apps/desktop/src-tauri/tauri.conf.json",
        )
        for name in self.manifests:
            self.write(name, '{"version": "1.2.3-rc.4"}')
        for name in ("Cargo.toml", "apps/desktop/src-tauri/Cargo.toml"):
            self.write(name, '[package]\nversion = "1.2.3-rc.4"')
        self.write("bin/tailsync", "launcher")
        self.write("install.sh", "#!/bin/sh\n")
        self.write("apps/desktop/src-tauri/icons/128x128.png", "menu-icon")
        for name in (
            "cli-Linux/tailsync",
            "cli-Windows/tailsync.exe",
            "cli-macOS/tailsync-aarch64-apple-darwin",
            "cli-macOS/tailsync-x86_64-apple-darwin",
            "desktop-x86_64-pc-windows-msvc/nsis/TailSync_1.2.3-rc.4_x64-setup.exe",
            "desktop-aarch64-pc-windows-msvc/nsis/TailSync_1.2.3-rc.4_arm64-setup.exe",
            "desktop-x86_64-unknown-linux-gnu/deb/TailSync_1.2.3-rc.4_amd64.deb",
            "desktop-x86_64-unknown-linux-gnu/rpm/TailSync-1.2.3-rc.4-1.x86_64.rpm",
            "desktop-x86_64-unknown-linux-gnu/appimage/TailSync_1.2.3-rc.4_amd64.AppImage",
            "desktop-x86_64-unknown-linux-gnu/appimage/tools/linuxdeploy-x86_64.AppImage",
            "desktop-universal-apple-darwin/dmg/TailSync_1.2.3-rc.4_universal.dmg",
            "desktop-universal-apple-darwin/dmg/bundle_dmg.sh",
        ):
            self.write(f"artifacts/{name}", name)
        self.app = self.inputs / "desktop-universal-apple-darwin/macos/TailSync.app.zip"
        self.app.parent.mkdir()
        self.write_app(0o755)
        self.mac_update = self.app.with_name("TailSync.app.tar.gz")
        with tarfile.open(self.mac_update, "w:gz") as archive:
            binary = tarfile.TarInfo("TailSync.app/Contents/MacOS/tailsync-desktop")
            binary.mode = 0o755
            binary.size = len(b"example")
            archive.addfile(binary, io.BytesIO(b"example"))

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)

    def write_app(self, mode):
        binary = zipfile.ZipInfo("TailSync.app/Contents/MacOS/tailsync-desktop")
        binary.external_attr = mode << 16
        with zipfile.ZipFile(self.app, "w") as archive:
            archive.writestr(binary, b"example")

    def test_only_installers_and_executable_cli_are_included(self):
        version = package(self.root, self.inputs, self.output)
        self.assertEqual(version, "1.2.3-rc.4")
        files = sorted(p for p in self.output.iterdir() if p.name != "SHA256SUMS")
        self.assertEqual(len(files), 11)
        self.assertEqual(
            (self.output / f"TailSync_{version}_universal.app.tar.gz").read_bytes(),
            self.mac_update.read_bytes(),
        )
        self.assertEqual((self.output / f"TailSync_{version}_icon.png").read_text(), "menu-icon")
        self.assertIn("x86_64.rpm", (self.output / f"TailSync_{version}_x86_64.rpm").read_text())
        self.assertIn(
            "amd64.AppImage", (self.output / f"TailSync_{version}_amd64.AppImage").read_text()
        )
        self.assertEqual(
            (self.output / "install.sh").read_bytes(), (self.root / "install.sh").read_bytes()
        )
        self.assertTrue(
            all(p.name.startswith(f"TailSync_{version}_") for p in files if p.name != "install.sh")
        )
        checksums = "".join(
            f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in files
        )
        self.assertEqual((self.output / "SHA256SUMS").read_text(), checksums)
        with zipfile.ZipFile(self.output / f"TailSync_{version}_cli.zip") as cli:
            self.assertEqual(cli.read("bin/tailsync"), b"launcher")
            self.assertIn(b"x86_64-apple", cli.read("bin/tailsync-macos-x64"))
            self.assertIn(b"aarch64-apple", cli.read("bin/tailsync-macos-arm64"))
            self.assertEqual(len(cli.namelist()), 5)
            for item in cli.infolist():
                self.assertEqual((item.external_attr >> 16) & 0o777, 0o755)

    def test_empty_installer_blocks_release(self):
        next(self.inputs.rglob("*.deb")).write_bytes(b"")
        with self.assertRaises(ValueError):
            package(self.root, self.inputs, self.output)

    def test_only_the_current_rpm_build_is_published(self):
        rpm = next(self.inputs.rglob("*.rpm"))
        rpm.rename(rpm.with_name(rpm.name.replace("-1.x86_64", "-42.x86_64")))
        with self.assertRaises(ValueError):
            package(self.root, self.inputs, self.output, "41")
        package(self.root, self.inputs, self.root / "current", "42")

    def test_missing_mac_update_blocks_release(self):
        self.mac_update.unlink()
        with self.assertRaises(ValueError):
            package(self.root, self.inputs, self.output)

    def test_wrong_linux_architecture_blocks_release(self):
        linux = self.inputs / "desktop-x86_64-unknown-linux-gnu"
        for pattern in ("rpm/*.rpm", "deb/*.deb", "appimage/*.AppImage"):
            with self.subTest(pattern=pattern):
                package_file = next(linux.glob(pattern))
                wrong = package_file.with_name(
                    package_file.name.replace("amd64", "arm64").replace("x86_64", "aarch64")
                )
                package_file.rename(wrong)
                with self.assertRaises(ValueError):
                    package(self.root, self.inputs, self.root / package_file.suffix[1:])
                wrong.rename(package_file)

    def test_missing_install_script_blocks_release(self):
        (self.root / "install.sh").unlink()
        with self.assertRaises(ValueError):
            package(self.root, self.inputs, self.output)

    def test_missing_menu_icon_blocks_release(self):
        (self.root / "apps/desktop/src-tauri/icons/128x128.png").unlink()
        with self.assertRaises(ValueError):
            package(self.root, self.inputs, self.output)

    def test_unexecutable_mac_app_blocks_release(self):
        self.write_app(0o644)
        with self.assertRaises(ValueError):
            package(self.root, self.inputs, self.output)

    def test_mismatched_versions_block_release(self):
        self.write(self.manifests[0], '{"version": "1.2.4"}')
        with self.assertRaises(ValueError):
            read_version(self.root)
