#!/usr/bin/env python3
"""Tests of tests-guard.py: each way of losing a test is caught."""

import os
import subprocess
import sys
import tempfile

GUARD = os.path.join(os.path.dirname(os.path.abspath(__file__)), "tests-guard.py")
MAIN = {
    "crates/a/tests/t.rs": "#[test]\nfn one() {}\n\n#[tokio::test]\nasync fn two() {}\n",
    "crates/a/tests/macros/fail/case.rs": "fn main() {}\n",
    "crates/a/tests/macros/fail/case.stderr": "error\n",
}


def guard(pr_files, body=""):
    with tempfile.TemporaryDirectory() as root:
        for tree, files in (("main", MAIN), ("pr", pr_files)):
            for path, text in files.items():
                full = os.path.join(root, tree, path)
                os.makedirs(os.path.dirname(full), exist_ok=True)
                with open(full, "w", encoding="utf-8") as handle:
                    handle.write(text)
        body_file = os.path.join(root, "body.txt")
        with open(body_file, "w", encoding="utf-8") as handle:
            handle.write(body)
        return subprocess.run(
            [sys.executable, GUARD, os.path.join(root, "main"), os.path.join(root, "pr"), body_file],
            capture_output=True,
            text=True,
            check=False,
        ).returncode


def changed(path, text):
    files = dict(MAIN)
    files[path] = text
    return files


def main():
    t = "crates/a/tests/t.rs"
    rename_body = f"tests-guard: rename {t}::one -> {t}::uno\n"
    cases = [
        ("unchanged", guard(MAIN), 0),
        ("a test removed", guard(changed(t, "#[tokio::test]\nasync fn two() {}\n")), 1),
        ("ignore added", guard(changed(t, "#[test]\n#[ignore]\nfn one() {}\n#[tokio::test]\nasync fn two() {}\n")), 1),
        ("cfg_attr ignore added", guard(changed(t, "#[test]\n#[cfg_attr(miri, ignore)]\nfn one() {}\n#[tokio::test]\nasync fn two() {}\n")), 1),
        ("test attribute dropped", guard(changed(t, "fn one() {}\n#[tokio::test]\nasync fn two() {}\n")), 1),
        ("trybuild case removed", guard({k: v for k, v in MAIN.items() if not k.endswith(".stderr")}), 1),
        ("rename undeclared", guard(changed(t, "#[test]\nfn uno() {}\n#[tokio::test]\nasync fn two() {}\n")), 1),
        ("rename declared", guard(changed(t, "#[test]\nfn uno() {}\n#[tokio::test]\nasync fn two() {}\n"), rename_body), 0),
        ("rename onto an existing test", guard(changed(t, "#[tokio::test]\nasync fn two() {}\n"), f"tests-guard: rename {t}::one -> {t}::two\n"), 1),
        ("cfg on the test", guard(changed(t, "#[test]\n#[cfg(any())]\nfn one() {}\n#[tokio::test]\nasync fn two() {}\n")), 1),
        ("cfg on its module", guard(changed(t, "#[cfg(any())]\nmod off {\n#[test]\nfn one() {}\n#[tokio::test]\nasync fn two() {}\n}\n")), 1),
        ("cfg(test) module is fine", guard(changed(t, "#[cfg(test)]\nmod tests {\n#[test]\nfn one() {}\n#[tokio::test]\nasync fn two() {}\n}\n")), 0),
        ("a new test", guard(changed(t, MAIN[t] + "#[test]\nfn three() {}\n")), 0),
    ]
    failed = [name for name, got, want in cases if got != want]
    for name in failed:
        print(f"FAIL: {name}")
    print(f"{len(cases) - len(failed)}/{len(cases)} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
