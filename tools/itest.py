# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Run the foreground tests, asking before each one.

uv run tools/itest.py

Foreground tests act on the real desktop: they open windows, and later ones
will click and type. Each one runs only if you answer y. There is no flag to
skip the questions, because the answers are the approval.
"""

import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NEXTEST = ROOT / ".tools" / "bin" / "cargo-nextest.exe"
FILTER = "binary(foreground)"


def nextest(*args: str, **kw) -> subprocess.CompletedProcess:
    # callers read returncode themselves
    return subprocess.run([str(NEXTEST), "nextest", *args], check=False, cwd=ROOT, **kw)


def foreground_tests() -> list[str]:
    out = nextest(
        "list",
        "--run-ignored",
        "only",
        "-E",
        FILTER,
        "--message-format",
        "json",
        capture_output=True,
        text=True,
    )
    if out.returncode != 0:
        sys.stderr.write(out.stderr)
        raise SystemExit(out.returncode)
    names = []
    for suite in json.loads(out.stdout)["rust-suites"].values():
        for name, case in suite["testcases"].items():
            if case["filter-match"]["status"] == "matches":
                names.append(name)
    return sorted(names)


def ask(name: str) -> bool:
    try:
        answer = input(f"  {name}\n  Run it? [y/N] ")
    except EOFError:
        # no terminal to ask on, so nobody approved it
        print()
        return False
    return answer.strip().lower() in ("y", "yes")


def main() -> int:
    if not NEXTEST.exists():
        print("cargo-nextest is missing, run `uv run tools/fetch.py` first")
        return 1

    tests = foreground_tests()
    if not tests:
        print("no foreground tests")
        return 0

    print("These tests act on your real desktop. Answer y to run one.\n")
    approved = [t for t in tests if ask(t)]
    if not approved:
        print("nothing approved, nothing run")
        return 0

    picked = " | ".join(f"test(={t})" for t in approved)
    env = dict(os.environ, WINMCP_FOREGROUND="1")
    run = nextest(
        "run",
        "--profile",
        "foreground",
        "--run-ignored",
        "only",
        "-E",
        f"{FILTER} & ({picked})",
        env=env,
    )
    return run.returncode


if __name__ == "__main__":
    sys.exit(main())
