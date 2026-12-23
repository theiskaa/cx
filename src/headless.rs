//! Adapts launches without a terminal, such as pipes, scripts, and other agents.

use std::ffi::{OsStr, OsString};

/// Codex commands that already work without a terminal. `resume` and `fork` are left out
/// because `codex exec` provides the versions that do.
const COMMANDS: [&str; 31] = [
    "agents",
    "app",
    "app-server",
    "apply",
    "archive",
    "cloud",
    "completion",
    "debug",
    "delete",
    "doctor",
    "e",
    "exec",
    "exec-server",
    "execpolicy",
    "features",
    "help",
    "login",
    "logout",
    "mcp",
    "mcp-server",
    "migrate-nfs-db",
    "migrate-rollouts",
    "plugin",
    "queue",
    "remote-control",
    "responses-api-proxy",
    "review",
    "sandbox",
    "stdio-to-uds",
    "unarchive",
    "update",
];

const OPTIONS_WITH_VALUE: [&str; 33] = [
    "-c",
    "--config",
    "--enable",
    "--disable",
    "--remote",
    "--remote-auth-token-env",
    "--env",
    "-i",
    "--image",
    "-m",
    "--model",
    "--local-provider",
    "-p",
    "--profile",
    "-s",
    "--sandbox",
    "-C",
    "--cd",
    "--add-dir",
    "-a",
    "--ask-for-approval",
    "-o",
    "--output-last-message",
    "--output-schema",
    "--color",
    "--effort",
    "--verbosity",
    "--reasoning-summary",
    "--service-tier",
    "--web-search",
    "--approvals-reviewer",
    "--thread-source",
    "--cyber-access-program",
];

/// Options that `codex exec` accepts only before its `resume` and `fork` commands.
const OPTIONS_BEFORE_SESSION: [&str; 16] = [
    "--add-dir",
    "--approve-for-me",
    "-C",
    "--cd",
    "--color",
    "--local-provider",
    "--no-read-memories",
    "--no-subagents",
    "--oss",
    "-p",
    "--profile",
    "--read-memories",
    "-s",
    "--sandbox",
    "--service-tier",
    "--subagents",
];

/// Selects `codex exec` when the arguments would otherwise open the interactive interface.
pub(crate) fn codex_args(args: &[OsString]) -> Vec<OsString> {
    let end = options_end(args);
    let asks_for_information = args[..end]
        .iter()
        .any(|arg| is_one_of(arg, &["-h", "--help", "-V", "--version"]));
    let is_command = args.get(end).is_some_and(|arg| is_one_of(arg, &COMMANDS));
    if asks_for_information || is_command {
        args.to_vec()
    } else {
        exec_args(args, end)
    }
}

fn is_one_of(arg: &OsStr, list: &[&str]) -> bool {
    arg.to_str().is_some_and(|arg| list.contains(&arg))
}

/// Finds the first argument that is not an option: a command, a prompt, or `--`.
fn options_end(args: &[OsString]) -> usize {
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if arg == "--" || arg == "-" || !arg.as_encoded_bytes().starts_with(b"-") {
            return index;
        }
        index += if is_one_of(arg, &OPTIONS_WITH_VALUE) {
            2
        } else {
            1
        };
    }
    args.len()
}

/// Separates a value attached to its option, as in `--cd=dir`, `-Cdir`, or `-C=dir`.
fn split_option(arg: &str) -> (&str, Option<&str>) {
    if arg.starts_with("--") {
        return match arg.split_once('=') {
            Some((option, value)) => (option, Some(value)),
            None => (arg, None),
        };
    }
    match arg.split_at_checked(2) {
        Some((option, value)) if arg.starts_with('-') && !value.is_empty() => {
            (option, Some(value.strip_prefix('=').unwrap_or(value)))
        }
        _ => (arg, None),
    }
}

/// Translates the options that only the interactive interface accepts.
fn exec_args(args: &[OsString], options_end: usize) -> Vec<OsString> {
    let continues_session = args
        .get(options_end)
        .is_some_and(|arg| is_one_of(arg, &["resume", "fork"]));
    let mut adapted = vec![OsString::from("exec")];
    let mut session = Vec::new();
    let mut remaining = args.iter().enumerate();
    while let Some((index, arg)) = remaining.next() {
        let in_session = continues_session && index >= options_end;
        let destination = if in_session {
            &mut session
        } else {
            &mut adapted
        };
        let Some(text) = arg.to_str() else {
            destination.push(arg.clone());
            continue;
        };
        if text == "--" {
            destination.push(arg.clone());
            destination.extend(remaining.by_ref().map(|(_, arg)| arg.clone()));
            break;
        }
        let (option, attached) = split_option(text);
        let translated = match option {
            "-a" | "--ask-for-approval" => {
                let policy = attached
                    .map(OsStr::new)
                    .or_else(|| remaining.next().map(|(_, arg)| arg.as_os_str()));
                policy.map_or_else(|| vec![arg.clone()], approval)
            }
            "--search" => ["--web-search", "live"].map(OsString::from).to_vec(),
            // These only change how the interface is displayed, hosted, or lists sessions.
            "--no-alt-screen" | "--no-daemon" | "--include-non-interactive" => Vec::new(),
            _ if attached.is_none() && OPTIONS_WITH_VALUE.contains(&option) => {
                let value = remaining.next().map(|(_, arg)| arg.clone());
                std::iter::once(arg.clone()).chain(value).collect()
            }
            _ => vec![arg.clone()],
        };
        if in_session && !OPTIONS_BEFORE_SESSION.contains(&option) {
            session.extend(translated);
        } else {
            adapted.extend(translated);
        }
    }
    adapted.extend(session);
    adapted
}

// Codex accepts `-a` before `exec` but ignores it, so the policy goes through the configuration.
fn approval(policy: &OsStr) -> Vec<OsString> {
    let mut setting = OsString::from("approval_policy=\"");
    setting.push(policy);
    setting.push("\"");
    vec![OsString::from("-c"), setting]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapt(args: &[&str]) -> Vec<String> {
        let args: Vec<_> = args.iter().map(OsString::from).collect();
        codex_args(&args)
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect()
    }

    #[test]
    fn prompts_and_sessions_run_through_exec() {
        for args in [
            vec![],
            vec!["fix the tests"],
            vec!["-"],
            vec!["--json", "fix the tests"],
            vec!["-m", "exec", "fix the tests"],
            vec!["-o", "review", "fix the tests"],
            vec!["--", "-a", "--search"],
            vec!["--", "login"],
            vec!["resume", "--last", "continue"],
        ] {
            let adapted = adapt(&args);
            assert_eq!(adapted[0], "exec");
            assert_eq!(adapted[1..], args);
        }
    }

    #[test]
    fn interactive_options_are_translated_for_exec() {
        let never = "approval_policy=\"never\"";
        for (args, expected) in [
            (vec!["-a", "never", "hi"], vec!["exec", "-c", never, "hi"]),
            (
                vec!["hi", "--ask-for-approval=never"],
                vec!["exec", "hi", "-c", never],
            ),
            (
                vec!["--search", "--no-alt-screen", "hi"],
                vec!["exec", "--web-search", "live", "hi"],
            ),
            (
                vec!["-m", "--search", "hi"],
                vec!["exec", "-m", "--search", "hi"],
            ),
            (vec!["-anever", "hi"], vec!["exec", "-c", never, "hi"]),
            (vec!["-a=never", "hi"], vec!["exec", "-c", never, "hi"]),
            (
                vec![
                    "-m",
                    "x",
                    "resume",
                    "--last",
                    "-C",
                    "dir",
                    "-sread-only",
                    "-a",
                    "never",
                    "hi",
                ],
                vec![
                    "exec",
                    "-m",
                    "x",
                    "-C",
                    "dir",
                    "-sread-only",
                    "resume",
                    "--last",
                    "-c",
                    never,
                    "hi",
                ],
            ),
            (
                vec!["resume", "--include-non-interactive", "id", "--", "-C"],
                vec!["exec", "resume", "id", "--", "-C"],
            ),
        ] {
            assert_eq!(adapt(&args), expected);
        }
    }

    #[test]
    fn commands_and_information_flags_are_unchanged() {
        for args in [
            vec!["exec", "fix the tests"],
            vec!["-c", "model=x", "exec", "fix the tests"],
            vec!["login", "status"],
            vec!["agents"],
            vec!["--version"],
            vec!["--help"],
        ] {
            assert_eq!(adapt(&args), args);
        }
    }
}
