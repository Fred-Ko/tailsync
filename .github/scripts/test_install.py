"""네트워크와 사용자 계정에 접근하지 않고 실제 sh 진입점을 실행한다."""

import hashlib
import json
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

# 설치기는 gh의 --jq와 curl + jq에서 같은 필터를 사용한다.
GH = r"""
[ "$1 $2 $3" = 'api --hostname github.com' ] || exit 3
shift 3
if [ "$1" = -H ]; then
    [ "$2" = 'Accept: application/octet-stream' ] || exit 4
    cat "$HOME/${3##*/}"
else
    [ "$2" = --jq ] || exit 5
    printf '%s\n' "$1" >> "$HOME/requests"
    jq -r "$3" "$HOME/release.json"
fi
"""
CURL = r"""
if [ -n "$GH_TOKEN" ]; then
    case "$*" in *"$GH_TOKEN"*) exit 6 ;; esac
    read -r auth
    [ "$auth" = "Authorization: Bearer $GH_TOKEN" ] || exit 7
else
    [ "$2" = --netrc-optional ] || exit 9
fi
while [ "$1" != -o ]; do shift; done
case "$3" in
    https://api.github.com/repos/Fred-Ko/tailsync/releases/assets/*) cat "$HOME/${3##*/}" >"$2" ;;
    https://api.github.com/repos/Fred-Ko/tailsync/releases\?*) cat "$HOME/release.json" >"$2" ;;
    *) exit 8 ;;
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
        self.target.parent.mkdir(parents=True)
        for cmd in ("cat", "mkdir", "rm", "head", "chmod", "mv", "unzip", "awk", "mktemp", "jq"):
            (self.bin / cmd).symlink_to(shutil.which(cmd))
        checksum = "sha256sum" if shutil.which("sha256sum") else "shasum"
        (self.bin / checksum).symlink_to(shutil.which(checksum))
        self.stub("gh", GH)
        self.stub("uname", 'case "$1" in -s) echo "$SYSTEM";; -m) echo "$CPU";; esac')
        self.manifest = self.root / "1"
        self.archive = self.root / "2"
        with zipfile.ZipFile(self.archive, "w") as archive:
            for platform in ("linux-x64", "macos-arm64", "macos-x64"):
                archive.writestr(f"bin/tailsync-{platform}", platform)
        self.manifest.write_text(f"{digest(self.archive)}  {CLI}\n")
        self.publish()

    def stub(self, name, script):
        path = self.bin / name
        path.write_text("#!/bin/sh\nset -eu\n" + script + "\n")
        path.chmod(0o755)

    def publish(self, *, single=False, draft=False, tag=TAG, filename=CLI):
        release = {
            "tag_name": tag,
            "draft": draft,
            "prerelease": "-" in tag,
            "published_at": "2026-02-02T00:00:00Z",
            "assets": [
                {"id": i, "name": name, "state": "uploaded", "digest": f"sha256:{digest(path)}"}
                for i, name, path in ((1, "SHA256SUMS", self.manifest), (2, filename, self.archive))
            ],
        }
        older = dict(release, published_at="2026-01-01T00:00:00Z", tag_name="v1.0.0")
        newer = dict(release, published_at="2026-02-03T00:00:00Z", draft=True, tag_name="v2.0.0")
        (self.root / "release.json").write_text(
            json.dumps(release if single else [newer, older, release])
        )

    def install(self, *args, success=True, system="Linux", cpu="x86_64", token="test_token"):
        env = {
            "HOME": str(self.root),
            "PATH": str(self.bin),
            "TMPDIR": str(self.temp),
            "GH_TOKEN": token,
            "SYSTEM": system,
            "CPU": cpu,
        }
        result = subprocess.run(
            ["/bin/sh", "-s", "--", *args],
            check=False,
            input=INSTALLER.read_text(),
            cwd=self.root,
            capture_output=True,
            text=True,
            env=env,
            timeout=15,
        )
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)
        if token:
            self.assertNotIn(token, result.stdout + result.stderr)
        self.assertEqual(list(self.temp.iterdir()), [])
        self.assertEqual(list(self.root.rglob(".tailsync.*")), [])
        return result

    def test_newest_published_includes_prereleases_and_skips_draft(self):
        self.assertIn(TAG, self.install().stdout)
        self.assertEqual(self.target.read_text(), "linux-x64")
        self.assertTrue(self.target.stat().st_mode & 0o111)
        self.install()
        self.assertEqual(self.target.read_text(), "linux-x64")

    def test_mac_architecture_and_tag_with_build_number(self):
        self.publish(single=True)
        for cpu, platform in (("arm64", "macos-arm64"), ("x86_64", "macos-x64")):
            prefix = self.root / f"설치 위치 {cpu}"
            self.install("--prefix", prefix, "--tag", TAG, system="Darwin", cpu=cpu)
            self.assertEqual((prefix / "bin/tailsync").read_text(), platform)
        self.assertIn(f"/releases/tags/{TAG}", (self.root / "requests").read_text())

    def test_curl_without_gh_keeps_token_out_of_arguments(self):
        (self.bin / "gh").unlink()
        self.stub("curl", CURL)
        self.install()
        self.assertEqual(self.target.read_text(), "linux-x64")

    def test_netrc_works_when_gh_is_not_signed_in(self):
        self.stub("gh", "exit 1")
        self.stub("curl", CURL)
        (self.root / ".netrc").touch(mode=0o600)
        self.install(token="")
        self.assertEqual(self.target.read_text(), "linux-x64")

    def test_stable_only_accepts_a_published_stable_release(self):
        self.publish(single=True)
        self.assertIn("정식 릴리스", self.install("--stable", success=False).stderr)
        name = "TailSync_1.2.3_cli.zip"
        self.manifest.write_text(f"{digest(self.archive)}  {name}\n")
        self.publish(single=True, tag="v1.2.3+build.16", filename=name)
        self.assertIn("v1.2.3+build.16", self.install("--stable").stdout)
        self.assertIn("/releases/latest", (self.root / "requests").read_text())

    @unittest.skipUnless(os.environ.get("TAILSYNC_RELEASE_DIR"), "실제 배포 파일이 필요합니다.")
    def test_packaged_cli_and_linux_desktop(self):
        # 배포 전 실제 ZIP, DEB, 체크섬을 설치기에 통과시킨다. 네트워크만 대체한다.
        release = Path(os.environ["TAILSYNC_RELEASE_DIR"])
        (cli,) = release.glob("TailSync_*_cli.zip")
        tag = f"v{cli.name.split('_')[1]}+build.1"
        shutil.copyfile(release / "SHA256SUMS", self.manifest)
        shutil.copyfile(cli, self.archive)
        self.publish(filename=cli.name, tag=tag)
        self.install()
        with zipfile.ZipFile(cli) as archive:
            self.assertEqual(self.target.read_bytes(), archive.read("bin/tailsync-linux-x64"))

        for cmd in ("ar", "tar", "gzip", "rpm2archive"):
            (self.bin / cmd).symlink_to(shutil.which(cmd))
        for option, suffix in (
            ("--deb", "amd64.deb"),
            ("--rpm", "x86_64.rpm"),
            ("--appimage", "amd64.AppImage"),
        ):
            with self.subTest(option=option):
                (package,) = release.glob(f"TailSync_*_{suffix}")
                shutil.copyfile(package, self.archive)
                self.publish(filename=package.name, tag=tag)
                prefix = self.root / f"설치 위치 {option}"
                self.install(option, "--prefix", prefix)
                app = prefix / "lib/TailSync"
                menu = (prefix / "share/applications/TailSync.desktop").read_text()
                if option == "--appimage":
                    program = app / "TailSync.AppImage"
                    self.assertEqual(digest(program), digest(package))
                else:
                    program = app / "tailsync-desktop"
                    self.assertTrue((app / "icon.png").is_file())
                    self.assertTrue((app / "gstreamer-1.0/libgsttauriasset.so").is_file())
                    self.assertIn(f"Icon={app}/icon.png", menu)
                self.assertTrue(program.stat().st_mode & 0o111)
                self.assertIn(f'"{program}"', menu)

    def test_desktop_falls_back_to_appimage_without_unpackers(self):
        name = "TailSync_1.2.3-rc.4_amd64.AppImage"
        self.archive.write_bytes(b"portable app")
        self.manifest.write_text(f"{digest(self.archive)}  {name}\n")
        self.publish(filename=name)
        self.install("--desktop")
        self.assertEqual(
            (self.root / ".local/lib/TailSync/TailSync.AppImage").read_bytes(), b"portable app"
        )

    def test_linux_packages_are_x86_64_only(self):
        for option in ("--deb", "--rpm", "--appimage", "--desktop"):
            for cpu in ("arm64", "aarch64"):
                self.install(option, cpu=cpu, success=False)
        for option in ("--deb", "--rpm", "--appimage"):
            self.install(option, system="Darwin", success=False)
        self.install("--appimage", "--deb", success=False)
        self.assertFalse((self.root / "requests").exists())

    def test_corruption_or_invalid_checksum_list_preserves_existing_install(self):
        self.target.write_bytes(b"previous")
        for path in (self.archive, self.manifest):
            old = path.read_bytes()
            path.write_bytes(b"damaged")
            self.assertIn("SHA-256", self.install(success=False).stderr)
            path.write_bytes(old)
        row = self.manifest.read_text()
        for invalid in (row + row, row.replace(CLI, CLI + ".other"), "0" * 64 + "  " + CLI):
            self.manifest.write_text(invalid)
            self.publish()
            self.assertIn("SHA256SUMS", self.install(success=False).stderr)
        self.assertEqual(self.target.read_bytes(), b"previous")

    def test_incomplete_archive_preserves_existing_install(self):
        self.target.write_bytes(b"previous")
        with zipfile.ZipFile(self.archive, "w") as archive:
            archive.writestr("bin/tailsync-macos-arm64", b"wrong")
        self.manifest.write_text(f"{digest(self.archive)}  {CLI}\n")
        self.publish()
        self.install(success=False)
        self.assertEqual(self.target.read_bytes(), b"previous")

    def test_reject_draft_and_mismatched_tag(self):
        self.publish(single=True, draft=True)
        self.install("--tag", TAG, success=False)
        self.publish(single=True)
        self.install("--tag", "v1.2.3", success=False)
        self.assertFalse(self.target.exists())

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
        self.assertFalse((self.root / "requests").exists())
