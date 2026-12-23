# cx

Run Codex and Claude Code under separate accounts.

## Install

On macOS or Linux, install Codex or Claude Code, then run

```sh
curl --proto '=https' -fsSL https://raw.githubusercontent.com/theiskaa/cx/main/install.sh | sh
```

The installer downloads the latest release to `~/.local/bin/cx` and verifies its checksum.

## Usage

```sh
cx add work       # choose a provider and sign in
cx work           # launch that account
cx                # pick an account
cx list           # list accounts
cx login work     # sign in again
cx rename work office   # keep everything, change the name
cx remove work    # remove an account
```

If both providers have a `work` account, `cx work` asks which one to open. Use `cx codex:work` or `cx claude:work` to choose directly.

Renaming keeps the account's sign-in, settings, and history.

### Default account

```sh
cx default claude:work      # a plain `claude` now opens work
cx default                  # show what `claude` and `codex` open
cx default --reset claude   # go back to ~/.claude
```

The first time, cx offers to add `~/.local/share/cx/bin` to the front of your `PATH`. After that, switching the default takes effect immediately. If you were not signed in to the CLI before, the first account you add becomes the default.

A session started from another one keeps its account, because `CLAUDE_CONFIG_DIR` and `CODEX_HOME` take priority over the default.

### Pipes, scripts, and agents

```sh
git diff | cx work "review this"
cx work "summarize this repo" > summary.txt
```

Without a terminal, Codex accounts run through `codex exec`, so its options work too, such as `cx work --json "..."`. Claude Code prints its reply when its output is piped. Add `-p` if only its input is.

If `ANTHROPIC_API_KEY` is set, Claude Code uses it instead of the account's sign-in.
