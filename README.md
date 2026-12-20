# cx

Run Codex and Claude Code with separate work and personal accounts. Give each account a name and launch it from any terminal.

```sh
cx add work      # choose Claude Code and sign in
cx add work      # choose Codex and sign in
cx add personal  # add another account for either provider

cx personal      # one match opens directly
cx work          # choose between your two work accounts
cx               # pick from all accounts
```

`cx list` shows each account's provider and sign-in state, including its email when available. Use `cx login work` to sign in again or `cx remove work` to delete a profile. Both ask which provider you mean when the name matches two accounts.

### Direct shortcuts and scripts

```sh
cx claude:work -p "Summarize these changes"
cx codex:work exec "Summarize these changes"
cx add claude:personal
cx login claude:personal
```

A qualified name works wherever a command accepts an account name. Arguments after a launch shortcut go to the selected CLI. Without a terminal, an ambiguous name exits with an error and prints both shortcuts. For compatibility, a noninteractive `cx add work` creates a Codex profile. Removal always requires terminal confirmation.

### Profile storage

| Provider | Default directory | Override | Passed to the CLI |
| --- | --- | --- | --- |
| Codex | `~/.codex-profiles/<name>` | `CX_PROFILES_DIR` | `CODEX_HOME` |
| Claude Code | `~/.claude-profiles/<name>` | `CX_CLAUDE_PROFILES_DIR` | `CLAUDE_CONFIG_DIR` |

Use separate roots for the two providers. If `HOME` is unset, cx discovers accounts in the roots you configured explicitly. Existing Codex accounts work in place. New Codex profiles link `~/.codex/config.toml` when available. Claude profiles have their own settings and session history. Claude Code manages their credentials. cx uses the resolved profile path for credential lookups. If a previous build stored a macOS login under a differently spelled or symlinked path, run `cx login claude:<name>` once to sign in at the resolved path. The pre-launch status check honors `--settings`, `--setting-sources`, and Claude’s bare, restricted, and safe modes. cx reports external authentication such as an API key. If an option could also be a literal argument to another flag, cx reports that it could not determine the authentication method.

After an interrupted sign-in, retry with `cx login <name>`. Confirmed removal signs out the selected account and deletes its local profile data, including session history. A confirmation expires if another terminal replaces that profile. Removing a profile that is itself a symlink only unlinks it.

### Install

On macOS or Linux, install the Codex CLI, Claude Code, or both. The executable for each provider you use must be on your path. From this checkout run

```sh
cargo install --locked --path .
```
