# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Run the foreground tests, after one question for the whole set.

uv run tools/itest.py [WORD]

Foreground tests act on the real desktop: they open windows, and later ones
will click and type. The script lists them and runs them all if you answer y.
There is no flag to skip the question, because the answer is the approval.

With WORD, only the tests whose name contains it are listed and run.
"""

import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NEXTEST = ROOT / ".tools" / "bin" / "cargo-nextest.exe"
# window_host is a helper that the other tests start, not a test
FILTER = "binary(foreground) & !test(=window_host)"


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


def ask() -> bool:
    try:
        answer = input("Run them all? [y/N] ")
    except EOFError:
        # no terminal to ask on, so nobody approved it
        print()
        return False
    return answer.strip().lower() in ("y", "yes")


def main() -> int:
    if not NEXTEST.exists():
        print("cargo-nextest is missing, run `uv run tools/fetch.py` first")
        return 1

    word = sys.argv[1] if len(sys.argv) > 1 else ""
    tests = [t for t in foreground_tests() if word in t]
    if not tests:
        print("no foreground tests" + (f" match {word!r}" if word else ""))
        return 0

    print("These tests act on your real desktop:\n")
    for t in tests:
        print(f"  {t}")
    print()
    print("Some take the foreground and press Esc. One opens a WinMCP prompt:")
    print("click Allow when it appears.\n")
    if not ask():
        print("nothing approved, nothing run")
        return 0

    # name the listed tests, so one added after the question never runs
    picked = " | ".join(f"test(={t})" for t in tests)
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
