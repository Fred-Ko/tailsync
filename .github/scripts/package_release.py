"""검증을 마친 빌드에서 설치 파일, 플랫폼별 CLI와 체크섬만 선별한다."""

import hashlib
import json
import os
import re
import shutil
import stat
import tarfile
import tomllib
import zipfile
from pathlib import Path


def read_version(root: Path) -> str:
    desktop = root / "apps/desktop"
    tauri = desktop / "src-tauri"
    versions = {
        tomllib.loads((parent / "Cargo.toml").read_text())["package"]["version"]
        for parent in (root, tauri)
    }
    for manifest in (desktop / "package.json", tauri / "tauri.conf.json"):
        versions.add(json.loads(manifest.read_text())["version"])
    if len(versions) != 1:
        raise ValueError(f"앱과 CLI의 버전이 다릅니다. {sorted(versions)}")
    version = versions.pop()
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?", version):
        raise ValueError(f"릴리스 버전을 확인하세요. {version!r}")
    return version


def required(path: Path) -> Path:
    if path.is_symlink() or not path.is_file() or path.stat().st_size == 0:
        raise ValueError(f"배포 파일이 없거나 비어 있습니다. {path}")
    return path


def package_cli(root: Path, artifacts: Path, destination: Path) -> None:
    # Actions에서 압축을 풀면 Unix 실행 권한이 사라질 수 있다.
    mac = artifacts / "cli-macOS"
    programs = {
        "tailsync": root / "bin/tailsync",
        "tailsync-linux-x64": artifacts / "cli-Linux/tailsync",
        "tailsync-macos-arm64": mac / "tailsync-aarch64-apple-darwin",
        "tailsync-macos-x64": mac / "tailsync-x86_64-apple-darwin",
        "tailsync-windows-x64.exe": artifacts / "cli-Windows/tailsync.exe",
    }
    with zipfile.ZipFile(destination, "x") as archive:
        for name, source in programs.items():
            entry = zipfile.ZipInfo(f"bin/{name}")
            entry.create_system = 3
            entry.external_attr = (stat.S_IFREG | 0o755) << 16
            entry.compress_type = zipfile.ZIP_DEFLATED
            with required(source).open("rb") as src, archive.open(entry, "w") as dst:
                shutil.copyfileobj(src, dst)


def write_checksums(output: Path) -> None:
    files = sorted(path for path in output.iterdir() if path.name != "SHA256SUMS")
    with (output / "SHA256SUMS").open("w", encoding="utf-8") as sums:
        for path in files:
            with required(path).open("rb") as source:
                digest = hashlib.file_digest(source, "sha256").hexdigest()
            sums.write(f"{digest}  {path.name}\n")


def package(root: Path, artifacts: Path, output: Path, rpm_release: str = "1") -> str:
    version = read_version(root)
    prefix = f"TailSync_{version}"
    mac = artifacts / "desktop-universal-apple-darwin"
    linux = artifacts / "desktop-x86_64-unknown-linux-gnu"
    installers = {
        "x64-setup.exe": artifacts / "desktop-x86_64-pc-windows-msvc/nsis",
        "arm64-setup.exe": artifacts / "desktop-aarch64-pc-windows-msvc/nsis",
        "amd64.deb": linux / "deb",
        "amd64.AppImage": linux / "appimage",
        "universal.dmg": mac / "dmg",
    }
    output.mkdir()
    for suffix, directory in installers.items():
        name = f"{prefix}_{suffix}"
        shutil.copyfile(required(directory / name), output / name)

    # Tauri의 RPM 파일명에는 패키지 릴리스 번호가 따로 붙는다.
    if not re.fullmatch(r"[1-9][0-9]*", rpm_release):
        raise ValueError("Invalid RPM release number")
    rpm = required(linux / "rpm" / f"TailSync-{version}-{rpm_release}.x86_64.rpm")
    shutil.copyfile(rpm, output / f"{prefix}_x86_64.rpm")

    # AppImage를 실행하지 않고도 사용자 앱 메뉴에 같은 아이콘을 등록한다.
    icon = required(root / "apps/desktop/src-tauri/icons/128x128.png")
    shutil.copyfile(icon, output / f"{prefix}_icon.png")

    app = required(mac / "macos/TailSync.app.zip")
    with zipfile.ZipFile(app) as archive:
        binary = archive.getinfo("TailSync.app/Contents/MacOS/tailsync-desktop")
        if not binary.file_size or not (binary.external_attr >> 16) & 0o111:
            raise ValueError("Mac 앱의 실행 파일 또는 실행 권한이 없습니다.")
    shutil.copyfile(app, output / f"{prefix}_universal-macos.zip")
    update = required(mac / "macos/TailSync.app.tar.gz")
    with tarfile.open(update, "r:gz") as archive:
        binary = archive.getmember("TailSync.app/Contents/MacOS/tailsync-desktop")
        if not binary.isfile() or not binary.size or not binary.mode & 0o111:
            raise ValueError("Invalid macOS updater bundle")
    shutil.copyfile(update, output / f"{prefix}_universal.app.tar.gz")
    package_cli(root, artifacts, output / f"{prefix}_cli.zip")
    shutil.copyfile(required(root / "install.sh"), output / "install.sh")

    write_checksums(output)
    return version


if __name__ == "__main__":
    version = package(
        Path.cwd(), Path("artifacts"), Path("release"), os.environ.get("TAILSYNC_BUILD_NUMBER", "1")
    )
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as outputs:
        print(f"version={version}", file=outputs)
