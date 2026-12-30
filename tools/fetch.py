# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Fetch the tools pinned in tools.lock.json into .tools/.

uv run tools/fetch.py            fetch what is missing or out of date
uv run tools/fetch.py --check    only report, exit 1 if anything is off
uv run tools/fetch.py hash URL   print the sha256 of a download, for the lock
"""

import argparse
import hashlib
import json
import shutil
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parent.parent
LOCK = ROOT / "tools.lock.json"
TOOLS = ROOT / ".tools"
BIN = TOOLS / "bin"
TMP = TOOLS / ".tmp"

ARCHIVES = ("zip", "tar.gz", "none")


class FetchError(Exception):
    pass


def load_lock() -> dict:
    lock = json.loads(LOCK.read_text(encoding="utf-8"))
    if lock.get("version") != 1:
        raise FetchError(f"{LOCK.name}: unknown lock version {lock.get('version')!r}")
    tools = lock.get("tools", {})
    for name, tool in tools.items():
        for key in ("version", "url", "sha256"):
            if not tool.get(key):
                raise FetchError(f"{name}: missing {key!r}")
        if tool.get("archive", "none") not in ARCHIVES:
            raise FetchError(f"{name}: archive must be one of {', '.join(ARCHIVES)}")
    return tools


def download(url: str, dest: Path) -> str:
    """Stream url into dest and return its sha256."""
    req = urllib.request.Request(url, headers={"User-Agent": "winmcp-fetch"})
    digest = hashlib.sha256()
    with urllib.request.urlopen(req) as resp, open(dest, "wb") as out:
        while chunk := resp.read(1 << 20):
            digest.update(chunk)
            out.write(chunk)
    return digest.hexdigest()


def stripped(member: str, strip: int) -> PurePosixPath | None:
    parts = PurePosixPath(member.replace("\\", "/")).parts
    if any(p == ".." for p in parts) or member.startswith(("/", "\\")) or ":" in member:
        raise FetchError(f"unsafe path in archive: {member}")
    parts = parts[strip:]
    return PurePosixPath(*parts) if parts else None


def members(archive: Path, kind: str):
    """Yield (path, open_fn) for each regular file in the archive."""
    if kind == "zip":
        with zipfile.ZipFile(archive) as zf:
            for info in zf.infolist():
                if not info.is_dir():
                    yield info.filename, lambda i=info: zf.open(i)
    else:
        with tarfile.open(archive, "r:gz") as tf:
            for info in tf:
                # links are skipped on purpose, none of the locked archives need them
                if info.isfile():
                    yield info.name, lambda i=info: tf.extractfile(i)


def unpack(archive: Path, tool: dict, name: str, into: Path):
    kind = tool.get("archive", "none")
    if kind == "none":
        filename = tool.get("file") or PurePosixPath(tool["url"]).name
        shutil.copyfile(archive, into / filename)
        return
    strip = tool.get("strip", 0)
    count = 0
    for member, open_member in members(archive, kind):
        rel = stripped(member, strip)
        if rel is None:
            continue
        target = into.joinpath(*rel.parts)
        target.parent.mkdir(parents=True, exist_ok=True)
        with open_member() as src, open(target, "wb") as out:
            shutil.copyfileobj(src, out)
        count += 1
    if count == 0:
        raise FetchError(f"{name}: nothing left after strip={strip}")


def stamp_of(dest: Path) -> dict | None:
    try:
        return json.loads((dest / ".stamp").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def problems(name: str, tool: dict) -> list[str]:
    dest = TOOLS / name
    stamp = stamp_of(dest)
    if stamp is None:
        return ["not fetched"]
    found = []
    if stamp.get("sha256") != tool["sha256"]:
        found.append(f"have {stamp.get('version')}, lock wants {tool['version']}")
    for exe in tool.get("bin", []):
        if not (BIN / Path(exe).name).is_file():
            found.append(f"bin/{Path(exe).name} missing")
    return found


def fetch(name: str, tool: dict):
    # flush so this lands before any error on stderr
    print(f"fetching {name} {tool['version']}", flush=True)
    TMP.mkdir(parents=True, exist_ok=True)
    download_path = TMP / f"{name}.download"
    staging = TMP / name
    shutil.rmtree(staging, ignore_errors=True)
    staging.mkdir()
    try:
        got = download(tool["url"], download_path)
        if got != tool["sha256"]:
            raise FetchError(
                f"{name}: sha256 mismatch\n  lock: {tool['sha256']}\n  got:  {got}"
            )
        unpack(download_path, tool, name, staging)
        for exe in tool.get("bin", []):
            if not (staging / exe).is_file():
                raise FetchError(f"{name}: bin entry {exe!r} not found in download")
        (staging / ".stamp").write_text(
            json.dumps({"version": tool["version"], "sha256": tool["sha256"]}) + "\n",
            encoding="utf-8",
        )
        # swap in only once everything checked out, so a failed fetch leaves the old copy alone
        dest = TOOLS / name
        shutil.rmtree(dest, ignore_errors=True)
        staging.rename(dest)
        BIN.mkdir(exist_ok=True)
        for exe in tool.get("bin", []):
            shutil.copy2(dest / exe, BIN / Path(exe).name)
    finally:
        download_path.unlink(missing_ok=True)
        shutil.rmtree(staging, ignore_errors=True)


def cmd_fetch(check: bool) -> int:
    tools = load_lock()
    bad = 0
    for name, tool in tools.items():
        found = problems(name, tool)
        if not found:
            continue
        if check:
            print(f"{name}: {'; '.join(found)}")
            bad += 1
        else:
            try:
                fetch(name, tool)
            finally:
                shutil.rmtree(TMP, ignore_errors=True)
    if check:
        print(
            "all tools ok"
            if not bad
            else f"{bad} tool(s) need fetching, run: uv run tools/fetch.py"
        )
        return 1 if bad else 0
    print(f"tools are up to date in {TOOLS.relative_to(ROOT)}")
    return 0


def cmd_hash(url: str) -> int:
    TMP.mkdir(parents=True, exist_ok=True)
    path = TMP / "hash.download"
    try:
        print(download(url, path))
    finally:
        shutil.rmtree(TMP, ignore_errors=True)
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Fetch the tools pinned in tools.lock.json."
    )
    parser.add_argument(
        "--check", action="store_true", help="only report, do not download"
    )
    sub = parser.add_subparsers(dest="cmd")
    hash_cmd = sub.add_parser("hash", help="print the sha256 of a URL")
    hash_cmd.add_argument("url")
    args = parser.parse_args()
    try:
        if args.cmd == "hash":
            return cmd_hash(args.url)
        return cmd_fetch(args.check)
    except FetchError as e:
        print(f"error: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
