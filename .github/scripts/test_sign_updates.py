import base64
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from sign_updates import ENDPOINT, TARGETS, sign_updates, verify

ROOT = Path(__file__).resolve().parents[2]
CLI = ROOT / "apps/desktop/node_modules/.bin/tauri"


class UpdateSigning(unittest.TestCase):
    def test_rejects_unsigned_or_different_build(self):
        for fields in ("timestamp:1", "timestamp:1\tversion:1.0.0+build.10"):
            content = f"comment\nsignature\ntrusted comment: {fields}\nsignature\n"
            signature = base64.b64encode(content.encode()).decode()
            with self.assertRaises(ValueError):
                verify(Path("unused"), signature, "1.0.0+build.11", "")

    def test_rejects_ambiguous_build_identifier(self):
        for number in ("", "0", "01", "-1", "../tmp", "42\n"):
            with self.assertRaises(ValueError):
                sign_updates(ROOT, Path("unused"), number)

    def test_release_targets_cover_only_supported_installers(self):
        self.assertEqual(
            sorted(target for targets in TARGETS.values() for target in targets),
            [
                "darwin-aarch64",
                "darwin-x86_64",
                "linux-x86_64-appimage",
                "linux-x86_64-deb",
                "linux-x86_64-rpm",
                "windows-aarch64",
                "windows-x86_64",
            ],
        )

    @unittest.skipUnless(CLI.is_file() and shutil.which("minisign"), "Needs Tauri CLI and minisign")
    def test_real_signatures_bind_every_platform_and_reject_modified_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            output = root / "release"
            output.mkdir()
            desktop = root / "apps/desktop"
            (desktop / "src-tauri").mkdir(parents=True)
            (desktop / "node_modules").symlink_to(CLI.parents[1], target_is_directory=True)
            for parent in (root, desktop / "src-tauri"):
                (parent / "Cargo.toml").write_text('[package]\nversion = "1.0.0"')
            (desktop / "package.json").write_text('{"version":"1.0.0"}')
            key = root / "temporary.key"
            password = "test-only"
            subprocess.run(
                [CLI, "signer", "generate", "--ci", "--password", password, "-w", key],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            public = Path(f"{key}.pub").read_text().strip()
            updater = {"endpoints": [ENDPOINT], "pubkey": public, "requireSignedVersion": True}
            config = {"version": "1.0.0", "plugins": {"updater": updater}}
            (desktop / "src-tauri/tauri.conf.json").write_text(json.dumps(config))
            for suffix in TARGETS:
                (output / f"TailSync_1.0.0_{suffix}").write_text(suffix)
            with patch.dict(
                os.environ,
                TAURI_SIGNING_PRIVATE_KEY=key.read_text().strip(),
                TAURI_SIGNING_PRIVATE_KEY_PASSWORD=password,
            ):
                sign_updates(root, output, "42")
            manifest = json.loads((output / "latest.json").read_text())
            self.assertEqual(manifest["version"], "1.0.0+build.42")
            self.assertEqual(len(manifest["platforms"]), 7)
            for suffix, targets in TARGETS.items():
                artifact = output / f"TailSync_1.0.0_{suffix}"
                for target in targets:
                    entry = manifest["platforms"][target]
                    self.assertTrue(entry["url"].endswith(f"/v1.0.0%2Bbuild.42/{artifact.name}"))
                    verify(artifact, entry["signature"], manifest["version"], public)
            self.assertIn("  latest.json\n", (output / "SHA256SUMS").read_text())
            artifact.write_bytes(b"modified")
            with self.assertRaises(subprocess.CalledProcessError):
                verify(artifact, entry["signature"], manifest["version"], public)
