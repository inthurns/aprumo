#!/usr/bin/env python3
"""Tests of tests-guard.py: each way of losing a test is caught."""

import json
import os
import subprocess
import sys
import tempfile

GUARD = os.path.join(os.path.dirname(os.path.abspath(__file__)), "tests-guard.py")
TREE = {
    "crates/a/tests/macros/fail/case.rs": "fn main() {}\n",
    "crates/a/tests/macros/fail/case.stderr": "error\n",
    "examples/b/tests/snapshots/authorization__policies.snap": "permit\n",
}
FILTERED = "filtered"
NO_MATCH_FIELD = "no-filter-match"
TESTS = {"a::t::one": False, "a::t::two": False, "cli::new::three": False}


def listing(tests):
    """A `cargo nextest list --message-format json` with these tests
    (value: ignored?, or FILTERED for one a `default-filter` leaves out)."""
    suites = {}
    for key, ignored in tests.items():
        binary, name = key.rsplit("::", 1)
        suite = suites.setdefault(binary, {"testcases": {}})
        if ignored == NO_MATCH_FIELD:
            case = {"kind": "test", "ignored": False}
        elif ignored == FILTERED:
            case = {"kind": "test", "ignored": False,
                    "filter-match": {"status": "mismatch", "reason": "default-filter"}}
        else:
            case = {"kind": "test", "ignored": ignored, "filter-match": {"status": "matches"}}
        suite["testcases"][name] = case
    return {"rust-suites": suites}


def guard(tests=None, tree=None, body=""):
    with tempfile.TemporaryDirectory() as root:
        for name, files in (("main", TREE), ("pr", TREE if tree is None else tree)):
            for path, text in files.items():
                full = os.path.join(root, name, path)
                os.makedirs(os.path.dirname(full), exist_ok=True)
                with open(full, "w", encoding="utf-8") as handle:
                    handle.write(text)
            os.makedirs(os.path.join(root, name), exist_ok=True)
        lists = []
        for name, found in (("main", TESTS), ("pr", TESTS if tests is None else tests)):
            # Two listings per tree, as the CI's two invocations.
            paths = []
            for part, keep in (("one", lambda k: k.startswith("a::")), ("two", lambda k: not k.startswith("a::"))):
                path = os.path.join(root, f"{name}-{part}.json")
                with open(path, "w", encoding="utf-8") as handle:
                    json.dump(listing({k: v for k, v in found.items() if keep(k)}), handle)
                paths.append(path)
            lists.append(",".join(paths))
        body_file = os.path.join(root, "body.txt")
        with open(body_file, "w", encoding="utf-8") as handle:
            handle.write(body)
        args = [os.path.join(root, "main"), os.path.join(root, "pr"), body_file, *lists]
        return subprocess.run(
            [sys.executable, GUARD, *args], capture_output=True, text=True, check=False
        ).returncode


def without(mapping, key):
    return {k: v for k, v in mapping.items() if k != key}


def main():
    rename = "tests-guard: rename a::t::one -> a::t::uno\n"
    renamed = {"a::t::uno": False, "a::t::two": False, "cli::new::three": False}
    cases = [
        ("unchanged", guard(), 0),
        ("a test no longer compiled in", guard(without(TESTS, "a::t::one")), 1),
        ("a test newly ignored", guard({**TESTS, "a::t::one": True}), 1),
        ("a trybuild case removed", guard(tree=without(TREE, "crates/a/tests/macros/fail/case.stderr")), 1),
        ("a protected snapshot removed", guard(tree=without(TREE, "examples/b/tests/snapshots/authorization__policies.snap")), 1),
        ("a rename not declared", guard(renamed), 1),
        ("a rename declared", guard(renamed, body=rename), 0),
        ("a rename onto an existing test", guard(without(TESTS, "a::t::one"), body="tests-guard: rename a::t::one -> a::t::two\n"), 1),
        ("two renames onto one test", guard({"a::t::x": False, "cli::new::three": False}, body="tests-guard: rename a::t::one -> a::t::x\ntests-guard: rename a::t::two -> a::t::x\n"), 1),
        ("a new test", guard({**TESTS, "a::t::four": False}), 0),
        ("a test of the second invocation gone", guard(without(TESTS, "cli::new::three")), 1),
        ("an ignored test un-ignored", guard({**TESTS, "a::t::one": False}), 0),
        ("a test a default-filter leaves out", guard({**TESTS, "a::t::one": FILTERED}), 1),
        ("a listing without filter-match", guard({**TESTS, "a::t::one": NO_MATCH_FIELD}), 1),
    ]
    failed = [name for name, got, want in cases if got != want]
    for name in failed:
        print(f"FAIL: {name}")
    print(f"{len(cases) - len(failed)}/{len(cases)} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
