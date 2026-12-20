# cx

Run Codex under separate accounts. Each account gets its own `CODEX_HOME`, so accounts never overwrite each other and can run side by side.

```
cx                     pick an account
cx <name> [args...]    run codex as that account
cx add [name]          add an account and sign it in
cx login [name]        sign an account in again
cx remove [name]       remove an account
cx list                list accounts
```

`cx` with no arguments opens the account picker. It checks sign-in with `codex login status` and displays an email when available. Without a terminal, pass the account name directly.

Accounts live in `~/.codex-profiles` (override with `CX_PROFILES_DIR`). A new account links `~/.codex/config.toml`, so settings stay shared.

If sign-in is interrupted, retry with `cx login <name>`. To delete a profile, run `cx remove <name>` in a terminal. After confirmation, cx signs the account out and deletes its local profile directory, including session history. For a profile directory that is itself a symlink, removal only unlinks it.

## Install

On macOS or Linux, install the Codex CLI and make sure `codex` is on your path. From this checkout, run:

```
cargo install --locked --path .
```
