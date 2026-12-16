#!/usr/bin/env python3
"""The attack tests stay (plan-leitura-execucao, L2).

Compares two trees, `main` and a pull request, and fails if the pull request
removes a test function, adds `#[ignore]` to one that ran, removes a
trybuild case (a `tests/macros/fail/*.rs` with its `.stderr`), or removes an
authorization or OpenAPI snapshot. A rename is accepted only when the pull
request's body declares it on a line of its own:

    tests-guard: rename <old key> -> <new key>

Keys are printed by this script (`path::function`, `trybuild::name`,
`snap::path`). CI runs the copy of this script that is on `main`, never the
pull request's, so a pull request cannot loosen its own guard.

Usage: tests-guard.py <main tree> <pull request tree> <pull request body file>
"""

import os
import re
import sys

ATTRIBUTE = re.compile(r"^\s*#\[")
FUNCTION = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)")
TEST_ATTRIBUTE = re.compile(r"#\[\s*(?:tokio::)?test\b")
IGNORE_ATTRIBUTE = re.compile(r"#\[\s*(?:ignore\b|cfg_attr\s*\(.*\bignore\b)")
# A `cfg` other than `cfg(test)` can compile a test away: it counts as an
# ignore, on the test or on any module of its file.
GATE = re.compile(r"#\[\s*cfg\s*\((?!\s*test\s*\)\s*\])")
MODULE = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+[A-Za-z_]")
RENAME = re.compile(r"^tests-guard: rename (\S+) -> (\S+)\s*$")
ROOTS = ("crates", "examples")


def rust_files(tree):
    for root in ROOTS:
        base = os.path.join(tree, root)
        for directory, _, files in os.walk(base):
            if "/target" in directory:
                continue
            for name in files:
                if name.endswith(".rs"):
                    path = os.path.join(directory, name)
                    yield path, os.path.relpath(path, tree)


def tests_in(tree):
    """Every test function: key -> ignored?"""
    found = {}
    for path, relative in rust_files(tree):
        with open(path, encoding="utf-8") as handle:
            lines = handle.read().splitlines()
        attributes = []
        gated_module = False
        tests = {}
        for line in lines:
            if ATTRIBUTE.match(line):
                attributes.append(line)
                continue
            if MODULE.match(line) and any(GATE.search(a) for a in attributes):
                gated_module = True
            match = FUNCTION.match(line)
            if match and any(TEST_ATTRIBUTE.search(a) for a in attributes):
                ignored = any(IGNORE_ATTRIBUTE.search(a) or GATE.search(a) for a in attributes)
                tests[f"{relative}::{match.group(1)}"] = ignored
            if line.strip() and not line.strip().startswith("//"):
                attributes = []
        for key, ignored in tests.items():
            found[key] = ignored or gated_module
    return found


def cases_in(tree):
    """trybuild cases and protected snapshots."""
    found = set()
    for path, relative in rust_files(tree):
        directory, name = os.path.split(path)
        if directory.endswith(os.path.join("tests", "macros", "fail")):
            if os.path.exists(path[:-3] + ".stderr"):
                found.add(f"trybuild::{relative}")
    for root in ROOTS:
        for directory, _, files in os.walk(os.path.join(tree, root)):
            if "/target" in directory:
                continue
            for name in files:
                protected = "authorization__" in name or "openapi" in name
                if name.endswith(".snap") and protected:
                    relative = os.path.relpath(os.path.join(directory, name), tree)
                    found.add(f"snap::{relative}")
    return found


def main():
    if len(sys.argv) != 4:
        print(__doc__)
        return 2
    main_tree, pr_tree, body_file = sys.argv[1:]
    with open(body_file, encoding="utf-8") as handle:
        body = handle.read()
    renames = {}
    for line in body.splitlines():
        match = RENAME.match(line.strip())
        if match:
            renames[match.group(1)] = match.group(2)

    before, after = tests_in(main_tree), tests_in(pr_tree)
    cases_before, cases_after = cases_in(main_tree), cases_in(pr_tree)
    problems = []
    # A rename moves one test to a name that did not exist: never onto a
    # test that main already has (that hides a removal), never two onto one.
    targets = list(renames.values())
    for old, new in sorted(renames.items()):
        if new in before or new in cases_before:
            problems.append(f"rename onto an existing test: {old} -> {new}")
        if targets.count(new) > 1:
            problems.append(f"two renames onto one test: {new}")
    for key, was_ignored in sorted(before.items()):
        new_key = renames.get(key, key)
        if new_key not in after:
            problems.append(f"test removed: {key}")
            continue
        if after[new_key] and not was_ignored:
            problems.append(f"test now #[ignore]: {new_key}")
    for key in sorted(cases_before):
        if renames.get(key, key) not in cases_after:
            problems.append(f"case removed: {key}")

    print(f"tests: {len(before)} on main, {len(after)} here; cases: {len(cases_before)} on main, {len(cases_after)} here")
    if problems:
        print("The attack tests must stay (removing one is a stop for the owner):")
        for problem in problems:
            print(f"  {problem}")
        return 1
    print("ok: no test removed or newly ignored")
    return 0


if __name__ == "__main__":
    sys.exit(main())
