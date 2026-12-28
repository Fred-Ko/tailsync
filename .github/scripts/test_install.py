"""실제 sh 설치기에 공개 릴리스 파일을 제공하고 사용자 계정과 네트워크는 격리한다."""

import hashlib
import os
import shutil
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

INSTALLER = Path(__file__).resolve().parents[2] / "install.sh"
TAG = "v1.2.3-rc.4+build.15"
CLI = "TailSync_1.2.3-rc.4_cli.zip"
APPIMAGE = "TailSync_1.2.3-rc.4_amd64.AppImage"
ICON = "TailSync_1.2.3-rc.4_icon.png"

# 실제 GitHub가 '+'를 %2B로 인코딩해 리다이렉트하는 경우도 포함한다.
CURL = r"""
case "$*" in *test_token* | *Authorization* | *netrc*) exit 6 ;; esac
output=
head=no
url=
while [ "$#" -gt 0 ]; do
    case "$1" in
        --head) head=yes ;;
        --output) output=$2; shift ;;
        https://*) url=$1 ;;
    esac
    shift
done
printf '%s\n' "$url" >>"$HOME/requests"
base=https://github.com/Fred-Ko/tailsync/releases
case "$url" in
    "$base/latest")
        [ "$head" = yes ] && [ "$output" = /dev/null ] || exit 7
        cat "$HOME/latest"
        ;;
    "$base/download/"*)
        [ "$head" = no ] || exit 8
        cat "$HOME/${url#"$base/"}" >"$output"
        ;;
    *) exit 9 ;;
esac
"""


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


class CurlInstall(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bin = self.root / "tools"
        self.bin.mkdir()
        self.temp = self.root / "tmp"
        self.temp.mkdir()
        self.target = self.root / ".local/bin/tailsync"
        self.app = self.root / ".local/lib/TailSync/TailSync.AppImage"
        self.target.parent.mkdir(parents=True)
        for cmd in ("cat", "mkdir", "rm", "chmod", "mv", "unzip", "awk", "sed", "mktemp"):
            (self.bin / cmd).symlink_to(shutil.which(cmd))
        checksum = "sha256sum" if shutil.which("sha256sum") else "shasum"
        (self.bin / checksum).symlink_to(shutil.which(checksum))
        self.stub("curl", CURL)
        self.stub("uname", 'case "$1" in -s) echo "$SYSTEM";; -m) echo "$CPU";; esac')
        self.latest = self.root / "latest"
        self.requests = self.root / "requests"
        self.set_latest(TAG)
        self.files = self.root / "download" / TAG
        self.files.mkdir(parents=True)
        self.manifest = self.files / "SHA256SUMS"
        self.archive = self.files / CLI
        with zipfile.ZipFile(self.archive, "w") as archive:
            for platform in ("linux-x64", "macos-arm64", "macos-x64"):
                archive.writestr(f"bin/tailsync-{platform}", platform)
        (self.files / APPIMAGE).write_bytes(b"portable app")
        self.manifest.write_text(
            "".join(f"{digest(self.files / name)}  {name}\n" for name in (CLI, APPIMAGE))
        )

    def stub(self, name, script):
        path = self.bin / name
        path.write_text("#!/bin/sh\nset -eu\n" + script + "\n")
        path.chmod(0o755)

    def set_latest(self, tag):
        encoded = tag.replace("+", "%2B")
        self.latest.write_text(f"https://github.com/Fred-Ko/tailsync/releases/tag/{encoded}")

    def install(
        self,
        *args,
        success=True,
        system="Linux",
        cpu="x86_64",
        token="",
        locale="C",
        messages="",
        all_locale="",
    ):
        result = subprocess.run(
            ["/bin/sh", "-s", "--", *args],
            check=False,
            input=INSTALLER.read_text(),
            cwd=self.root,
            capture_output=True,
            text=True,
            env={
                "HOME": str(self.root),
                "PATH": str(self.bin),
                "TMPDIR": str(self.temp),
                "GH_TOKEN": token,
                "SYSTEM": system,
                "CPU": cpu,
                "LANG": locale,
                "LC_MESSAGES": messages,
                "LC_ALL": all_locale,
            },
            timeout=40,
        )
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)
        self.assertNotIn("test_token", result.stdout + result.stderr)
        self.assertEqual(list(self.temp.iterdir()), [])
        self.assertEqual(list(self.root.rglob(".tailsync.*")), [])
        return result

    def test_default_installs_app_and_cli_from_one_public_release(self):
        output = self.install().stdout
        self.assertIn(TAG, output)
        self.assertIn("Installed TailSync", output)
        self.assertNotRegex(output, "[가-힣]")
        self.assertEqual(self.target.read_text(), "linux-x64")
        self.assertEqual(self.app.read_bytes(), b"portable app")
        self.assertTrue(self.target.stat().st_mode & 0o111)
        self.assertTrue(self.app.stat().st_mode & 0o111)
        urls = self.requests.read_text().splitlines()
        self.assertEqual(urls[0], "https://github.com/Fred-Ko/tailsync/releases/latest")
        self.assertEqual(len(urls), 4)
        self.assertTrue(all(f"/download/{TAG}/" in url for url in urls[1:]))
        self.install(token="test_token")

    def test_help_and_errors_follow_the_terminal_language(self):
        for locale in ("C", "en_US.UTF-8", "fr_FR.UTF-8", ""):
            with self.subTest(locale=locale):
                self.assertIn("Usage:", self.install("--help", locale=locale).stdout)
                self.assertIn(
                    "Unknown option", self.install("--invalid", locale=locale, success=False).stderr
                )
        self.assertIn("사용법", self.install("--help", locale="ko_KR.UTF-8").stdout)
        self.assertIn("설치 실패", self.install("--invalid", messages="ko", success=False).stderr)
        self.assertIn("Usage:", self.install("--help", messages="ko", all_locale="C").stdout)
        self.assertFalse(self.requests.exists())
        self.assertIn("설치 완료", self.install("--cli", locale="ko_KR.UTF-8").stdout)

    def test_mac_cli_only_uses_pinned_tag_and_correct_architecture(self):
        self.latest.unlink()
        for cpu, platform in (("arm64", "macos-arm64"), ("x86_64", "macos-x64")):
            prefix = self.root / f"설치 위치 {cpu}"
            self.install("--cli", "--prefix", prefix, "--tag", TAG, system="Darwin", cpu=cpu)
            self.assertEqual((prefix / "bin/tailsync").read_text(), platform)
            self.assertFalse((prefix / "Applications").exists())
        self.assertNotIn("/latest", self.requests.read_text())

    def test_desktop_only_and_version_alias(self):
        self.install("--desktop", "--version", TAG)
        self.assertEqual(self.app.read_bytes(), b"portable app")
        self.assertFalse(self.target.exists())
        menu = (self.root / ".local/share/applications/TailSync.desktop").read_text()
        self.assertIn("Icon=folder-sync\n", menu)

    def test_appimage_uses_verified_icon_and_rejects_corrupt_update(self):
        icon = self.files / ICON
        icon.write_bytes(b"menu icon")
        with self.manifest.open("a") as manifest:
            manifest.write(f"{digest(icon)}  {ICON}\n")
        self.install("--appimage")
        installed = self.app.parent / "icon.png"
        menu = (self.root / ".local/share/applications/TailSync.desktop").read_text()
        self.assertIn(f"Icon={installed}\n", menu)
        self.assertEqual(installed.read_bytes(), b"menu icon")
        icon.write_bytes(b"damaged")
        self.app.write_bytes(b"previous version")
        self.assertIn("SHA-256", self.install("--appimage", success=False).stderr)
        self.assertEqual(installed.read_bytes(), b"menu icon")
        self.assertEqual(self.app.read_bytes(), b"previous version")

    def test_stable_rejects_rc_even_if_github_marks_it_latest(self):
        self.assertIn("stable release", self.install("--stable", success=False).stderr)
        self.assertIn("정식 릴리스", self.install("--stable", locale="ko", success=False).stderr)
        self.assertFalse(self.target.exists())
        self.assertNotIn("SHA256SUMS", self.requests.read_text())
        tag = "v1.2.3+build.16"
        self.set_latest(tag)
        stable = self.files.parent / tag
        stable.mkdir()
        name = "TailSync_1.2.3_cli.zip"
        shutil.copyfile(self.archive, stable / name)
        (stable / "SHA256SUMS").write_text(f"{digest(self.archive)}  {name}\n")
        self.assertIn(tag, self.install("--stable", "--cli").stdout)

    @unittest.skipUnless(os.environ.get("TAILSYNC_RELEASE_DIR"), "실제 배포 파일이 필요합니다.")
    def test_packaged_cli_and_linux_desktop(self):
        release = Path(os.environ["TAILSYNC_RELEASE_DIR"]).resolve()
        (cli,) = release.glob("TailSync_*_cli.zip")
        tag = f"v{cli.name.split('_')[1]}+build.1"
        self.set_latest(tag)
        (self.files.parent / tag).symlink_to(release, target_is_directory=True)
        for cmd in ("ar", "tar", "gzip", "rpm2archive"):
            (self.bin / cmd).symlink_to(shutil.which(cmd))
        self.install()
        with zipfile.ZipFile(cli) as archive:
            self.assertEqual(self.target.read_bytes(), archive.read("bin/tailsync-linux-x64"))
        for option, suffix in (
            ("--deb", "amd64.deb"),
            ("--rpm", "x86_64.rpm"),
            ("--appimage", "amd64.AppImage"),
        ):
            with self.subTest(option=option):
                (package,) = release.glob(f"TailSync_*_{suffix}")
                prefix = self.root / f"설치 위치 {option}"
                self.install(option, "--prefix", prefix)
                app = prefix / "lib/TailSync"
                menu = (prefix / "share/applications/TailSync.desktop").read_text()
                if option == "--appimage":
                    program = app / "TailSync.AppImage"
                    self.assertEqual(digest(program), digest(package))
                    (icon,) = release.glob("TailSync_*_icon.png")
                    self.assertEqual(digest(app / "icon.png"), digest(icon))
                else:
                    program = app / "tailsync-desktop"
                    self.assertTrue((app / "gstreamer-1.0/libgsttauriasset.so").is_file())
                self.assertTrue((app / "icon.png").is_file())
                self.assertIn(f"Icon={app}/icon.png", menu)
                self.assertTrue(program.stat().st_mode & 0o111)
                self.assertIn(f'"{program}"', menu)
                self.assertFalse((prefix / "bin/tailsync").exists())

    def test_linux_packages_are_x86_64_only(self):
        for option in ("--deb", "--rpm", "--appimage", "--desktop", "--cli"):
            for cpu in ("arm64", "aarch64"):
                self.install(option, cpu=cpu, success=False)
        for option in ("--deb", "--rpm", "--appimage"):
            self.install(option, system="Darwin", success=False)
        self.install("--appimage", "--deb", success=False)
        self.install("--desktop", "--cli", success=False)
        self.assertFalse(self.requests.exists())

    def test_corruption_or_invalid_checksum_list_preserves_existing_install(self):
        self.target.write_bytes(b"previous")
        row = self.manifest.read_text()
        for invalid in (
            "",
            row + row,
            row.replace(CLI, CLI + ".other"),
            "0" * 64 + "  " + CLI,
            "xyz  " + CLI,
        ):
            self.manifest.write_text(invalid)
            self.assertIn("SHA256SUMS", self.install(success=False).stderr)
        self.manifest.write_text(row)
        self.archive.write_bytes(b"damaged")
        self.assertIn("SHA-256", self.install(success=False).stderr)
        self.assertEqual(self.target.read_bytes(), b"previous")

    def test_corrupt_desktop_or_missing_download_keeps_both_previous_files(self):
        self.install()
        self.target.write_bytes(b"old CLI")
        (self.files / APPIMAGE).write_bytes(b"damaged")
        self.assertIn("SHA-256", self.install(success=False).stderr)
        (self.files / APPIMAGE).unlink()
        self.install(success=False)
        self.assertEqual(self.target.read_bytes(), b"old CLI")
        self.assertEqual(self.app.read_bytes(), b"portable app")

    def test_incomplete_archive_preserves_existing_install(self):
        self.target.write_bytes(b"previous")
        with zipfile.ZipFile(self.archive, "w") as archive:
            archive.writestr("bin/tailsync-macos-arm64", b"wrong")
        self.manifest.write_text(f"{digest(self.archive)}  {CLI}\n")
        self.install("--cli", success=False)
        self.assertEqual(self.target.read_bytes(), b"previous")

    def test_reject_unexpected_redirect_or_tag_before_downloading(self):
        for url in (
            "https://example.org/releases/tag/v1.2.3",
            "https://github.com/Fred-Ko/tailsync/releases",
        ):
            self.latest.write_text(url)
            self.install(success=False)
        for tag in ("v1.2.3/../", "v1.2.3%2Fother", "v1.2.3?x", "v1.2.3\nv1.2.4"):
            self.set_latest(tag)
            self.install(success=False)
        self.assertNotIn("/download/", self.requests.read_text())

    def test_reject_unsafe_input_before_network(self):
        self.install("--tag", "../other", success=False)
        self.install("--stable", "--tag", TAG, success=False)
        self.install("--prefix", "relative", success=False)
        self.install(cpu="aarch64", success=False)
        self.stub("ditto", "exit 1")
        (self.root / "Applications/TailSync.app").mkdir(parents=True)
        self.install("--desktop", system="Darwin", success=False)
        self.target.symlink_to(self.archive)
        self.install(success=False)
        self.assertTrue(self.target.is_symlink())
        self.assertFalse(self.requests.exists())

    def test_mac_update_requires_a_regular_executable(self):
        self.stub("ditto", "exit 1")
        binary = self.root / "Applications/TailSync.app/Contents/MacOS/tailsync-desktop"
        binary.mkdir(parents=True)
        self.assertIn("Mac app executable", self.install(system="Darwin", success=False).stderr)
        binary.rmdir()
        binary.symlink_to(self.bin / "ditto")
        self.assertIn("Mac app executable", self.install(system="Darwin", success=False).stderr)
        self.assertTrue(binary.is_symlink())
        self.assertFalse(self.requests.exists())
