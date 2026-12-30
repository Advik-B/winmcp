# AGENTS.md

WinMCP is a consent-gated computer-use MCP server for Windows, written in Rust. The design is in `whitepaper.md`. Read it before you change how the server acts on windows.

## Setup

You need rustup, uv, Node 24, and Visual Studio Build Tools with the Windows SDK. Everything else is pinned in `tools.lock.json`:

```
uv run tools/fetch.py
uv run tools/export_detector.py
```

This puts the tools in `.tools/`, and their executables in `.tools/bin/`. `rust-toolchain.toml` pins Rust, and rustup picks it up on its own.

The box detector for the vision map ships only as TorchScript, so `export_detector.py` turns it into ONNX once. It installs torch, about 230 MB, on its first run. Nothing calls Python at runtime.

Build: `cargo build`. The hook DLL also needs 32-bit, so check `cargo build --target i686-pc-windows-msvc` too.
Test: `.tools/bin/cargo-nextest nextest run`. Licence and advisory check: `.tools/bin/cargo-deny check`.
Format with `cargo fmt` before you commit.

The tests in `crates/winmcp/tests/inspector.rs` drive `winmcp.exe` through the pinned MCP Inspector CLI, so they need Node. They run with the normal `nextest run`. To try a call by hand, use the same pin. Its `--strict` flag also reports tool schemas that some clients reject:

```
npx --yes @modelcontextprotocol/inspector@2.21.0 --cli target/debug/winmcp.exe --method tools/list --strict
```

The foreground tests in `crates/winmcp/tests/foreground.rs` act on the real desktop. They are ignored by default. Run them with `uv run tools/itest.py`, which lists them and asks once for the whole set. Pass a word, such as `shield`, to run only the tests whose name contains it. Agents must ask the person before running them, and must never set `WINMCP_FOREGROUND` themselves.

When you add the `ort` crate, use `cargo add ort --no-default-features` and point it at `.tools/onnxruntime`. Its default `download-binaries` feature fetches its own ONNX Runtime and ignores the one in the lock.

## Dependencies

- Do not hand-roll what a maintained crate already does. Use the crate.
- Use the latest version of a crate. Its API may differ from what you remember, so read its current docs on docs.rs before you write code against it.
- Change dependencies with the cargo CLI (`cargo add`, `cargo remove`), not by editing `Cargo.toml` by hand.
- Start new structure from a template, not from memory: `cargo new` for a crate, and the upstream template or examples for a framework such as Slint or rmcp.

## Commits

- Commit as the git user (`git config user.name` and `user.email`). Do not credit the model or the inference provider anywhere: no `Co-Authored-By` trailers, no "generated with" lines, and nothing like that in PRs, code or docs.
- Commit often, as you go. You do not need approval for a commit. Ask before every push or deploy.
- Keep the subject short and human. People skim these. The form is `type(scope): Did X which does Y`, for example `feat(shield): Added the Esc handoff which pauses the session`.
- If you need to say more, put it in the body, not the subject.
- One module per commit. Keep changes surgical.

## Scripts

Write scripts in Python and run them with `uv run`. Do not write shell, PowerShell or batch scripts. Use the standard library where you can, and declare any dependency in a PEP 723 header so that `uv run` installs it.

## Files

Keep files under about 600 lines. When a file grows past that, split it into a folder by responsibility.

Agents change files with their own Edit and Write tools. Do not edit files through scripts or shell commands, such as a Python script that replaces text, or `sed` or `Set-Content`.

## Docs

Write docs in simple technical English, for humans. Use short sentences and one name per thing. The README is for users: what WinMCP does, how to install it, and how to use it. Put developer detail somewhere else.
