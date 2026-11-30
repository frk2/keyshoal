"""Select verify.yml jobs for the paths changed in the tree CI builds."""

import os
import subprocess
import sys

RUST = {"rust", "rust_windows"}
LINUX = {"linux_gtk"}
WINDOWS = {"windows_winui"}
DESKTOP = LINUX | WINDOWS
PHONES = {"android", "ios_simulator"}
CARGO = RUST | {"rust_apple"} | DESKTOP | PHONES
JS = {"vectors", "ios_bundle", "android_bundle"}
ALL = CARGO | JS


def jobs_for_path(path):
    if path == "docs/spec.md":
        # Read by both the independent JS verifier and cargo test.
        return RUST | {"vectors"}
    if path in {"README.md", ".gitignore"} or (
        path.startswith("docs/") and path.endswith(".md")
    ):
        return set()

    if path in {"Cargo.toml", "Cargo.lock", "rust-toolchain.toml"} or (
        path.startswith("crates/") and path.endswith("/Cargo.toml")
    ):
        return CARGO  # Workspace resolution and --locked builds.
    if path in {"package.json", "package-lock.json", "mobile/package.json"}:
        return JS | DESKTOP | PHONES  # npm ci installs the root workspace.
    if path == "deny.toml":
        return {"rust"}
    if path == "scripts/check-rust-vectors.mjs":
        return {"vectors"}
    if path in {"scripts/keyshoal-dev-update", ".github/ci/test_dev_update.py"}:
        return set()  # The always-run changes job exercises the updater.

    if path.startswith(("crates/keyshoal-core/tests/", "crates/keyshoal-ffi/tests/", "crates/keyshoal-net/tests/")) or (
        path == "crates/keyshoal-ffi/src/kdf_tests.rs"
    ):
        return RUST
    if path == "crates/keyshoal-ffi/bindings-test/Smoke.kt":
        return {"rust"}
    if path == "crates/keyshoal-ffi/bindings-test/main.swift":
        return {"rust_apple"}
    if path.startswith(("crates/keyshoal-core/", "crates/keyshoal-ffi/")):
        return CARGO
    if path.startswith(("crates/keyshoal-net/", "crates/keyshoal-chrome-host/")):
        return RUST | DESKTOP  # LAN and the Chrome relay are desktop-only.
    if path.startswith("crates/keyshoal-bindgen/"):
        return RUST | {"rust_apple"} | PHONES  # Windows generates C# separately.
    if path == "crates/keyshoal-gtk/src/main.rs":
        return RUST | LINUX  # Contains the non-Linux stub built by rust-windows.
    if path.startswith("crates/keyshoal-gtk/"):
        return {"rust"} | LINUX

    if path.startswith("tests/fixtures/linux-setup-qr."):
        # The GTK renderer checks it; the Jest test and Apple's reader read it.
        return {"rust"} | LINUX | {"ios_bundle", "ios_simulator"}
    if path.startswith("tests/gtk/") or path in {"scripts/package-gtk-deb.sh", "scripts/install-gtk-launcher.sh"}:
        return LINUX
    if path.startswith("apps/windows/") or path in {"tests/check-windows-vault-acl.ps1", "tests/chrome-smoke-winui.mjs"}:
        return WINDOWS
    if path.startswith("extension/") or path in {"tests/chrome-fixture.mjs", "tests/chrome-extension.mjs"}:
        return DESKTOP

    if path.startswith(("mobile/modules/keyshoal-native/android/", "mobile/tests/android-")) or path in {
        "mobile/scripts/build-rust-android.sh", "mobile/tests/check-screens.mjs",
    }:
        return {"android"}
    if path.startswith(("mobile/modules/keyshoal-native/ios/", "mobile/tests/ios/")) or path == "mobile/scripts/build-rust-ios.sh":
        return {"ios_simulator"}
    if path.startswith("mobile/tests/") and path.endswith(".test.js"):
        return {"ios_bundle"}  # Jest runs in the js job.
    if path.startswith("mobile/"):
        return PHONES | {"ios_bundle", "android_bundle"}

    return ALL  # CI changes and unclassified files must not silently skip coverage.


def jobs_for_diff(base, head):
    # NUL-delimited paths handle whitespace and UTF-8. Treat renames as a
    # deletion plus an addition so both the old and new owners are checked.
    try:
        changed = subprocess.check_output([
            "git", "diff", "--name-only", "-z", "--no-renames", base, head, "--",
        ])
    except subprocess.CalledProcessError:
        print("Could not compare commits. Running all verification jobs.", file=sys.stderr)
        return ALL

    jobs = set()
    for path in changed.split(b"\0"):
        if path:
            jobs.update(jobs_for_path(os.fsdecode(path)))
    return jobs


def main(args):
    match args:
        case ["all"]:
            jobs = ALL
        case ["linux-gtk"]:
            jobs = LINUX
        case [base, head]:
            jobs = jobs_for_diff(base, head)
        case _:
            raise SystemExit("usage: affected.py all | linux-gtk | BASE HEAD")

    print("Selected jobs: " + (", ".join(sorted(jobs)) or "none"), file=sys.stderr)
    for job in sorted(ALL):
        print(f"{job}={str(job in jobs).lower()}")


if __name__ == "__main__":
    main(sys.argv[1:])
