#!/usr/bin/env python3
"""The attack tests stay (plan-leitura-execucao, L2).

Compares `main` and a pull request, and fails if the pull request removes a
test or ignores one that ran, removes a trybuild case (a
`tests/macros/fail/*.rs` with its `.stderr`), or removes an authorization or
OpenAPI snapshot. The tests come from the compiler, not from the text:
`cargo nextest list --run-ignored all --message-format json` on each tree,
with exactly the packages and features the CI runs them with (never
`--all-features`: a test behind a feature the CI does not turn on does not
run), so a test that no longer compiles in (a `cfg`, a feature, a module no
longer declared, `test = false`, a crate out of the workspace) counts as
removed, one nextest reports ignored counts as ignored, and one a
`default-filter` leaves out of the run counts as removed. Renaming a test
file changes its binary id: declare it as a rename. A rename is accepted only
when the pull request's body declares it on a line of its own:

    tests-guard: rename <old key> -> <new key>

Keys are printed by this script (`<binary id>::<test>`, `trybuild::<path>`,
`snap::<path>`). CI runs the copy of this script that is on `main`, never the
pull request's, so a pull request cannot loosen its own guard.

Usage: tests-guard.py <main tree> <pr tree> <body file> <main lists> <pr lists>
(lists: comma-separated JSON files, one per CI invocation)
"""

import json
import os
import re
import sys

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


def tests_in(listings):
    """Every test the nextest lists name (comma-separated files, one per
    CI invocation): key -> ignored? A test the listing does not match (a
    `default-filter` in `.config/nextest.toml` leaves it out of the run) is
    not there: the CI would not run it."""
    found = {}
    for listing in listings.split(","):
        with open(listing, encoding="utf-8") as handle:
            data = json.load(handle)
        for binary, suite in data.get("rust-suites", {}).items():
            for name, case in suite.get("testcases", {}).items():
                if "filter-match" not in case:
                    # A nextest that no longer says it: fail rather than
                    # count every test as gone or present by guess.
                    raise SystemExit(f"{listing}: {binary}::{name} has no filter-match")
                if case["filter-match"].get("status") != "matches":
                    continue
                found[f"{binary}::{name}"] = bool(case.get("ignored"))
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
    if len(sys.argv) != 6:
        print(__doc__)
        return 2
    main_tree, pr_tree, body_file, main_list, pr_list = sys.argv[1:]
    with open(body_file, encoding="utf-8") as handle:
        body = handle.read()
    renames = {}
    for line in body.splitlines():
        match = RENAME.match(line.strip())
        if match:
            renames[match.group(1)] = match.group(2)

    before, after = tests_in(main_list), tests_in(pr_list)
    if not before:
        # An empty listing of main would let every removal pass.
        print("main lists no test: the listing is broken")
        return 1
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
