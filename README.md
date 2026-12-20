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
cx remove work    # remove an account
```

If both providers have a `work` account, `cx work` asks which one to open. Use `cx codex:work` or `cx claude:work` to choose directly.
