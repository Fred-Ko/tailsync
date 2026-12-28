"""Sign verified native artifacts and publish a version-bound Tauri update manifest."""

import base64
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import quote

from package_release import read_version, required, write_checksums

REPOSITORY = "https://github.com/Fred-Ko/tailsync"
ENDPOINT = f"{REPOSITORY}/releases/latest/download/latest.json"
TARGETS = {
    "universal.app.tar.gz": ("darwin-aarch64", "darwin-x86_64"),
    "x64-setup.exe": ("windows-x86_64",),
    "arm64-setup.exe": ("windows-aarch64",),
    "amd64.AppImage": ("linux-x86_64-appimage",),
    "amd64.deb": ("linux-x86_64-deb",),
    "x86_64.rpm": ("linux-x86_64-rpm",),
}


def verify(path: Path, signature: str, version: str, public_key: str) -> None:
    signed = base64.b64decode(signature, validate=True)
    lines = signed.decode().splitlines()
    if len(lines) != 4 or not lines[2].startswith("trusted comment: "):
        raise ValueError("Invalid updater signature")
    fields = lines[2].split("\t")
    if [f for f in fields if f.startswith("version:")] != [f"version:{version}"]:
        raise ValueError("The signed version must match the update manifest")
    with tempfile.TemporaryDirectory() as tmp:
        key = Path(tmp) / "updater.pub"
        sig = Path(tmp) / "artifact.sig"
        key.write_bytes(base64.b64decode(public_key, validate=True))
        sig.write_bytes(signed)
        subprocess.run(
            ["minisign", "-V", "-q", "-p", key, "-x", sig, "-m", path],
            check=True,
            env={"PATH": os.environ["PATH"]},
        )


def sign_updates(root: Path, output: Path, build: str) -> None:
    if not re.fullmatch(r"[1-9][0-9]*", build):
        raise ValueError("Missing or invalid release build number")
    desktop = root / "apps/desktop"
    version = read_version(root)
    signed_version = f"{version}+build.{build}"
    tag = quote(f"v{signed_version}", safe="")
    updater = json.loads((desktop / "src-tauri/tauri.conf.json").read_text())["plugins"]["updater"]
    if updater["endpoints"] != [ENDPOINT] or updater["requireSignedVersion"] is not True:
        raise ValueError("Unexpected update channel or unsigned version")
    files = {
        required(output / f"TailSync_{version}_{suffix}"): platforms
        for suffix, platforms in TARGETS.items()
    }
    cli = desktop / "node_modules/.bin/tauri"
    platforms = {}
    for path, targets in files.items():
        subprocess.run(
            [cli, "signer", "sign", "--app-version", signed_version, path],
            check=True,
            stdout=subprocess.DEVNULL,
            stdin=subprocess.DEVNULL,
        )
        signature = required(Path(f"{path}.sig")).read_text().strip()
        verify(path, signature, signed_version, updater["pubkey"])
        for target in targets:
            platforms[target] = {
                "url": f"{REPOSITORY}/releases/download/{tag}/{path.name}",
                "signature": signature,
            }
    manifest = {"version": signed_version, "platforms": platforms}
    (output / "latest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    write_checksums(output)


if __name__ == "__main__":
    if not all(
        os.environ.get(k)
        for k in ("TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD")
    ):
        raise SystemExit("Missing release signing credentials")
    sign_updates(Path.cwd(), Path("release"), os.environ["TAILSYNC_BUILD_NUMBER"])
