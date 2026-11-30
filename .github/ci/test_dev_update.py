"""Exercise the Linux updater with a disposable home and fixture GitHub responses."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

UPDATER = Path(__file__).resolve().parents[2] / "scripts/keyshoal-dev-update"
HOST = "com.keyshoal.desktop.json"
CHROME = Path("usr/lib/keyshoal/chrome")
ARTIFACT = "keyshoal-linux-x64"
PACKAGE = "keyshoal_0.3.0_amd64.deb"

GH = """#!/usr/bin/env python3
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

base = Path(os.environ["HOME"])
fixture = json.loads((base / "fixture.json").read_text())
args = sys.argv[1:]
if args[:2] == ["run", "download"]:
    assert args[2] == fixture["download"]
    assert args[args.index("-n") + 1] == "keyshoal-linux-x64"
    target = Path(args[args.index("-D") + 1])
    for file in (base / "artifact").iterdir():
        shutil.copy(file, target / file.name)
else:
    assert args[:4] == ["api", "--method", "GET", "--paginate"]
    endpoint = args[4].split("/")
    if endpoint[-2] == "verify.yml":
        assert "branch=" + fixture["branch"] in args
        assert not any(arg.startswith("status=") for arg in args)
        data = {"workflow_runs": fixture["runs"]}
    elif endpoint[-1] == "artifacts":
        assert "name=keyshoal-linux-x64" in args
        data = {"artifacts": fixture["artifacts"].get(endpoint[-2], [])}
    elif endpoint[-1] == "jobs":
        assert "filter=latest" in args
        data = {"jobs": fixture["jobs"].get(endpoint[-2], [])}
    else:
        raise AssertionError(endpoint)
    subprocess.run(["jq", "-r", args[args.index("--jq") + 1]],
                   input=json.dumps(data), text=True, check=True)
"""


class DevUpdateTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        bin_dir = self.home / "bin"
        bin_dir.mkdir()
        gh = bin_dir / "gh"
        gh.write_text(GH)
        gh.chmod(0o755)
        self.env = {**os.environ, "HOME": str(self.home), "PATH": f"{bin_dir}:{os.environ['PATH']}"}
        self.fixture = {
            "branch": "main",
            "runs": [
                {"id": i, "head_sha": str(i) * 40, "conclusion": result}
                for i, result in [(5, "success"), (4, "failure"), (3, "failure"), (2, "failure"), (1, "success")]
            ],
            "artifacts": {
                str(i): [{"id": i, "name": ARTIFACT, "expired": i == 3}]
                for i in [4, 3, 2, 1]
            },
            "jobs": {
                str(i): [{"id": i, "name": "linux-gtk", "conclusion": result},
                         {"id": 10 + i, "name": "windows-winui", "conclusion": "failure"}]
                for i, result in [(5, "skipped"), (4, "failure"), (3, "success"), (2, "success"), (1, "success")]
            },
            "download": "2",
        }
        self.base = self.home / ".local/opt/keyshoal-dev"
        self.manifest = self.home / ".config/google-chrome/NativeMessagingHosts" / HOST
        self.base.mkdir(parents=True)
        (self.base / "current").symlink_to("1111111")
        self.manifest.parent.mkdir(parents=True)
        self.manifest.write_text("previous manifest")

    def make_artifact(self):
        root = self.home / "package"
        files = {
            "DEBIAN/control": "Package: keyshoal\nVersion: 0.3.0\nArchitecture: amd64\n"
                              "Maintainer: Test <test@example.invalid>\nDescription: Synthetic fixture\n",
            "usr/bin/keyshoal": "#!/bin/sh\nexit 99\n",
            str(CHROME / "keyshoal-chrome-host"): "#!/bin/sh\nexit 99\n",
            f"etc/opt/chrome/native-messaging-hosts/{HOST}": json.dumps({
                "name": "com.keyshoal.desktop", "type": "stdio",
                "path": "/usr/lib/keyshoal/chrome/keyshoal-chrome-host",
                "allowed_origins": ["chrome-extension://ikoicllklhklhofambnhoemholobnobc/"],
            }),
            **{f"usr/share/icons/hicolor/{p}/apps/{name}.svg": "<svg/>" for p, name in [
                ("scalable", "app.keyshoal.Vault"), ("symbolic", "app.keyshoal.Vault-symbolic")
            ]},
        }
        for rel, content in files.items():
            dest = root / rel
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(content)
        for exe in ("usr/bin/keyshoal", CHROME / "keyshoal-chrome-host"):
            (root / exe).chmod(0o755)
        artifact = self.home / "artifact"
        artifact.mkdir()
        subprocess.run(["dpkg-deb", "--build", "--root-owner-group", root, artifact / PACKAGE],
                       check=True, stdout=subprocess.DEVNULL)
        self.package = artifact / PACKAGE
        self.checksums = artifact / "SHA256SUMS"
        self.checksums.write_text(f"{hashlib.sha256(self.package.read_bytes()).hexdigest()}  {PACKAGE}\n")

    def update(self, *args):
        (self.home / "fixture.json").write_text(json.dumps(self.fixture))
        return subprocess.run([UPDATER, *args], env=self.env, capture_output=True, text=True)

    def assert_unchanged(self):
        self.assertEqual((self.base / "current").readlink(), Path("1111111"))
        self.assertEqual(self.manifest.read_text(), "previous manifest")
        self.assertFalse((self.base / "2222222").exists())

    def test_newest_successful_linux_job_with_unexpired_artifact(self):
        self.make_artifact()
        self.fixture["branch"] = "test/branch"
        result = self.update("test/branch")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("test/branch @ 2222222 (run 2)", result.stdout)
        self.assertEqual((self.base / "current").readlink(), Path("2222222"))
        self.assertEqual(json.loads(self.manifest.read_text())["path"],
                         str(self.base / "2222222" / CHROME / "keyshoal-chrome-host"))
        self.assertFalse(list((self.home / ".cache").iterdir()))

    def test_no_eligible_run_leaves_current_alone(self):
        self.fixture["artifacts"].pop("2")
        self.fixture["jobs"]["1"][0]["conclusion"] = "cancelled"
        result = self.update()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("No Build and verify run on main", result.stderr)
        self.assert_unchanged()

    def test_missing_package_checksum_leaves_current_alone(self):
        self.make_artifact()
        other = self.package.with_name("other")
        other.write_text("a different file with a valid checksum")
        digest = hashlib.sha256(other.read_bytes()).hexdigest()
        self.checksums.write_text(f"{digest}  other\n")
        result = self.update()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing checksum", result.stderr)
        self.assert_unchanged()

    def test_tampered_package_leaves_current_alone(self):
        self.make_artifact()
        with self.package.open("ab") as package:
            package.write(b"changed")
        result = self.update()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("SHA-256 mismatch", result.stderr)
        self.assert_unchanged()
