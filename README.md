# cx

Run Codex under separate accounts. Each profile gets its own `CODEX_HOME`, so accounts never overwrite each other and can run side by side.

```
cx login <name>        sign a profile in (creates it on first use)
cx <name> [args...]    run codex as that profile
cx list                list profiles
```

Profiles live in `~/.codex-profiles` (override with `CX_PROFILES_DIR`). A new profile links `~/.codex/config.toml`, so settings stay shared.

## Install

```
cargo install --path .
```
