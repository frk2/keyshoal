import subprocess
import tempfile
import unittest
from contextlib import chdir
from pathlib import Path

from affected import ALL, jobs_for_diff, jobs_for_path


class AffectedJobsTests(unittest.TestCase):
    def test_platform_and_shared_paths(self):
        cases = {
            "README.md": (),
            "docs/verification.md": (),
            "docs/spec.md": ("rust", "rust_windows", "vectors"),
            "mobile/src/kit.js": ("android", "android_bundle", "ios_simulator", "ios_bundle"),
            "mobile/modules/keyshoal-native/android/src/NearbySync.kt": ("android",),
            "mobile/modules/keyshoal-native/ios/NearbySync.swift": ("ios_simulator",),
            "mobile/scripts/build-rust-ios.sh": ("ios_simulator",),
            "mobile/tests/android-sync.mjs": ("android",),
            "mobile/tests/check-screens.mjs": ("android",),
            "mobile/tests/ios/smoke.yaml": ("ios_simulator",),
            "mobile/tests/ios/read-qr.swift": ("ios_simulator",),
            "mobile/tests/scan.test.js": ("ios_bundle",),
            "tests/fixtures/linux-setup-qr.png": ("rust", "linux_gtk", "ios_bundle", "ios_simulator"),
            "apps/windows/src/Keyshoal.App/App.cs": ("windows_winui",),
            "tests/chrome-smoke-winui.mjs": ("windows_winui",),
            "tests/gtk/ui_smoke.py": ("linux_gtk",),
            "scripts/package-gtk-deb.sh": ("linux_gtk",),
            "crates/keyshoal-gtk/src/app.rs": ("rust", "linux_gtk"),
            "crates/keyshoal-gtk/src/main.rs": ("rust", "rust_windows", "linux_gtk"),
            "extension/fill.js": ("linux_gtk", "windows_winui"),
            "tests/chrome-fixture.mjs": ("linux_gtk", "windows_winui"),
            "crates/keyshoal-chrome-host/src/main.rs": ("rust", "rust_windows", "linux_gtk", "windows_winui"),
            "crates/keyshoal-net/src/lan.rs": ("rust", "rust_windows", "linux_gtk", "windows_winui"),
            "crates/keyshoal-bindgen/src/main.rs": ("rust", "rust_windows", "rust_apple", "android", "ios_simulator"),
            "crates/keyshoal-ffi/tests/api.rs": ("rust", "rust_windows"),
            "crates/keyshoal-ffi/src/kdf_tests.rs": ("rust", "rust_windows"),
            "crates/keyshoal-ffi/bindings-test/Smoke.kt": ("rust",),
            "crates/keyshoal-ffi/bindings-test/main.swift": ("rust_apple",),
            "deny.toml": ("rust",),
            "scripts/check-rust-vectors.mjs": ("vectors",),
            "scripts/keyshoal-dev-update": (),
            ".github/ci/test_dev_update.py": (),
        }
        for path, jobs in cases.items():
            with self.subTest(path=path):
                self.assertEqual(jobs_for_path(path), set(jobs))

    def test_app_build_inputs(self):
        cargo_jobs = {"rust", "rust_apple", "rust_windows", "linux_gtk", "windows_winui", "android", "ios_simulator"}
        for path in ("crates/keyshoal-core/src/lib.rs", "crates/keyshoal-ffi/src/lib.rs", "Cargo.lock",
                     "Cargo.toml", "rust-toolchain.toml", "crates/keyshoal-gtk/Cargo.toml"):
            with self.subTest(path=path):
                self.assertEqual(jobs_for_path(path), cargo_jobs)

        npm_jobs = {"vectors", "ios_bundle", "android_bundle", "linux_gtk", "windows_winui", "android", "ios_simulator"}
        for path in ("package.json", "package-lock.json", "mobile/package.json"):
            with self.subTest(path=path):
                self.assertEqual(jobs_for_path(path), npm_jobs)

    def test_unknown_and_ci_paths_fall_back_to_all_jobs(self):
        for path in (".github/workflows/verify.yml", ".github/ci/affected.py", "unclassified/config.json"):
            with self.subTest(path=path):
                self.assertEqual(jobs_for_path(path), ALL)

    def test_git_diff_covers_both_sides_of_a_rename_and_the_whole_push(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)

            def git(*args):
                return subprocess.check_output(["git", *args], cwd=root, stderr=subprocess.PIPE)

            def commit(message):
                git("add", ".")
                git("-c", "user.name=CI Test", "-c", "user.email=ci@example.test", "-c", "commit.gpgsign=false",
                    "-c", "core.hooksPath=/dev/null", "commit", "-qm", message)

            def put(path, content):
                file = root / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(content)

            git("init", "-q")
            source = "mobile/tests/android-rename with space.mjs"
            destination = "mobile/tests/ios/rename with space.mjs"
            put(source, "rename fixture\n")
            commit("base")
            put("apps/windows/fixture", "Windows change\n")
            commit("first push commit")
            (root / destination).parent.mkdir(parents=True)
            git("mv", source, destination)
            commit("second push commit")
            put("docs/verification.md", "doc change\n")
            commit("docs-only change")

            with chdir(root):
                self.assertEqual(jobs_for_diff("HEAD~3", "HEAD~1"), {"windows_winui", "android", "ios_simulator"})
                self.assertEqual(jobs_for_diff("HEAD^1", "HEAD"), set())
                self.assertEqual(jobs_for_diff("missing-base", "HEAD"), ALL)


if __name__ == "__main__":
    unittest.main()
