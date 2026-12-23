use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output, Stdio};
use tempfile::{tempdir, TempDir};

struct Sandbox(TempDir);

impl Sandbox {
    fn new(codex: &str) -> Self {
        let root = tempdir().unwrap();
        let sandbox = Self(root);
        sandbox.install("codex", codex);
        sandbox
    }

    fn install(&self, tool: &str, script: &str) {
        let program = self.0.path().join(tool);
        fs::write(&program, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
        fs::set_permissions(program, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let root = self.0.path();
        let mut command = Command::new(env!("CARGO_BIN_EXE_cx"));
        command
            .args(args)
            .env_clear()
            .env("PATH", root)
            .env("HOME", root)
            .env("CX_PROFILES_DIR", root.join("profiles"))
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
}

#[test]
fn competing_adds_only_start_one_login() {
    let sandbox = Sandbox::new(r#"echo login >> "$CODEX_HOME/logins""#);
    let mut children: Vec<_> = (0..8)
        .map(|_| {
            sandbox
                .command(&["add", "work"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    let successes = children
        .iter_mut()
        .map(|child| child.wait().unwrap())
        .filter(|status| status.success())
        .count();
    assert_eq!(successes, 1);
    assert_eq!(
        fs::read_to_string(sandbox.0.path().join("profiles/work/logins")).unwrap(),
        "login\n"
    );
}

#[test]
fn interrupted_add_preserves_profile_for_login_retry() {
    let sandbox = Sandbox::new(
        r#"
        [ "$1" = login ]
        if [ -f "$CODEX_HOME/started" ]; then exit 0; fi
        echo started > "$CODEX_HOME/started"
        exit 1"#,
    );
    let add = sandbox.run(&["add", "work"]);
    assert!(!add.status.success());
    assert!(String::from_utf8_lossy(&add.stderr).contains("cx login codex:work"));
    assert!(sandbox.run(&["login", "work"]).status.success());
}

#[test]
fn list_uses_codex_status_for_each_profile() {
    let sandbox = Sandbox::new(
        r#"
        [ "$*" = 'login status' ]
        case "$CODEX_HOME" in
            */work) exit 0 ;;
            */old) echo 'Not logged in' >&2; exit 1 ;;
            *) echo 'cannot open credential store' >&2; exit 1 ;;
        esac"#,
    );
    let profiles = sandbox.0.path().join("profiles");
    for name in ["work", "old", "broken"] {
        fs::create_dir_all(profiles.join(name)).unwrap();
    }
    fs::write(profiles.join("old/auth.json"), "{}").unwrap();
    let list = sandbox.run(&["list"]);
    assert!(list.status.success());
    let output = String::from_utf8(list.stdout).unwrap();
    let rows: Vec<Vec<_>> = output
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(
        rows,
        [
            vec!["–", "Codex", "broken", "sign-in", "status", "unknown"],
            vec!["–", "Codex", "old", "not", "signed", "in"],
            vec!["✓", "Codex", "work", "signed", "in"],
        ]
    );
}

#[test]
fn list_distinguishes_a_missing_root_from_an_invalid_root() {
    let sandbox = Sandbox::new("exit 99");
    let missing = sandbox.run(&["list"]);
    assert!(missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stdout).contains("No accounts yet"));
    fs::write(sandbox.0.path().join("profiles"), "").unwrap();
    let invalid = sandbox.run(&["list"]);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("cannot list"));
}

const CLAUDE: &str = r#"
    case "$*" in
        "auth login") echo login >> "$CLAUDE_CONFIG_DIR/logins" ;;
        "auth logout") [ ! -f "$CLAUDE_CONFIG_DIR/block-logout" ] ;;
        "auth status --json")
            if [ -n "${ANTHROPIC_API_KEY:-}" ]; then
                echo '{"loggedIn":true,"authMethod":"api_key"}'
            elif [ -f "$CLAUDE_CONFIG_DIR/logins" ]; then
                echo '{"loggedIn":true,"authMethod":"claude.ai","email":"claude@example.com"}'
            else
                echo '{"loggedIn":false,"authMethod":"none"}'; exit 1
            fi ;;
        *) printf '%s\n' "$CLAUDE_CONFIG_DIR" "$@" ;;
    esac
"#;

#[test]
fn duplicate_names_require_a_choice_only_for_bare_shortcuts() {
    let sandbox = Sandbox::new(r#"[ "$*" = login ] || echo codex"#);
    sandbox.install("claude", CLAUDE);
    for name in ["codex:work", "claude:work", "claude:personal"] {
        assert!(sandbox.run(&["add", name]).status.success());
    }
    assert!(!sandbox.run(&["add", "claude:work"]).status.success());
    for args in [vec!["work"], vec!["login", "work"], vec!["remove", "work"]] {
        let out = sandbox.run(&args);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && error.contains("claude:work") && error.contains("codex:work")
        );
    }
    let accounts = sandbox.run(&["list"]);
    let accounts = String::from_utf8(accounts.stdout).unwrap();
    assert!(accounts.contains("Claude Code  work") && accounts.contains("claude@example.com"));
    assert!(sandbox.run(&["login", "claude:work"]).status.success());
    let root = sandbox.0.path().join(".claude-profiles");
    assert_eq!(
        fs::read_to_string(root.join("work/logins")).unwrap(),
        "login\nlogin\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("personal/logins")).unwrap(),
        "login\n"
    );
    assert_eq!(sandbox.run(&["codex:work"]).stdout, b"codex\n");

    let mut launches = Vec::new();
    for name in ["claude:work", "personal"] {
        launches.push(
            sandbox
                .command(&[name, "-p", "two words"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    for (child, name) in launches.into_iter().zip(["work", "personal"]) {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!(
                "{}\n-p\ntwo words\n",
                root.join(name).canonicalize().unwrap().display()
            )
        );
    }
}

#[test]
fn claude_uses_its_own_root_and_reports_external_credentials() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install("claude", CLAUDE);
    let root = sandbox.0.path().join("custom");
    let run = |args: &[&str]| {
        sandbox
            .command(args)
            .env("CX_CLAUDE_PROFILES_DIR", &root)
            .env("ANTHROPIC_API_KEY", "dummy-fixture")
            .output()
            .unwrap()
    };
    assert!(run(&["add", "claude:work"]).status.success());
    let output = run(&["work"]);
    assert_eq!(
        output.stdout,
        format!("{}\n", root.join("work").canonicalize().unwrap().display()).as_bytes()
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("api_key"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("dummy-fixture"));
}

#[test]
fn invalid_selectors_do_not_create_profiles() {
    let sandbox = Sandbox::new("exit 99");
    for name in [
        "other:work",
        "claude:",
        "claude:..",
        "codex:a:b",
        "claude:list",
    ] {
        assert!(!sandbox.run(&["add", name]).status.success());
    }
    assert!(!sandbox.0.path().join(".claude-profiles").exists());
    assert!(!sandbox.0.path().join("profiles").exists());
}

fn in_terminal(sandbox: &Sandbox, args: &[&str], steps: &[(&str, u8)]) -> Output {
    before_terminal_key(sandbox, args, steps, |_| {})
}

fn before_terminal_key(
    sandbox: &Sandbox,
    args: &[&str],
    steps: &[(&str, u8)],
    before_key: impl FnMut(&str),
) -> Output {
    drive_terminal(sandbox.command(args), steps, before_key)
}

fn drive_terminal(
    mut command: Command,
    steps: &[(&str, u8)],
    mut before_key: impl FnMut(&str),
) -> Output {
    use nix::poll::{poll, PollFd, PollFlags};
    use nix::pty::openpty;
    use nix::sys::termios::{cfmakeraw, tcgetattr, tcsetattr, SetArg};
    use std::io::{Read, Write};
    use std::os::fd::AsFd;
    use std::time::{Duration, Instant};

    let pty = openpty(None, None).unwrap();
    let mut mode = tcgetattr(&pty.slave).unwrap();
    cfmakeraw(&mut mode);
    tcsetattr(&pty.slave, SetArg::TCSANOW, &mode).unwrap();
    let mut terminal = fs::File::from(pty.master);
    let mut child = command
        .env("TERM", "xterm")
        .stdin(pty.slave.try_clone().unwrap())
        .stderr(pty.slave.try_clone().unwrap())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    for &(prompt, key) in steps {
        let mut screen = Vec::new();
        while !String::from_utf8_lossy(&screen).contains(prompt) {
            assert!(Instant::now() < deadline, "waiting for {prompt}");
            let mut fds = [PollFd::new(terminal.as_fd(), PollFlags::POLLIN)];
            if poll(&mut fds, 100u16).unwrap() > 0 {
                let mut bytes = [0; 4096];
                let count = terminal.read(&mut bytes).unwrap();
                screen.extend_from_slice(&bytes[..count]);
            }
        }
        before_key(prompt);
        terminal.write_all(&[key]).unwrap();
    }
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("{command:?} did not finish");
        }
        let mut fds = [PollFd::new(terminal.as_fd(), PollFlags::POLLIN)];
        if poll(&mut fds, 10u16).unwrap() > 0 {
            let mut bytes = [0; 4096];
            let _ = terminal.read(&mut bytes).unwrap();
        }
    }
    child.wait_with_output().unwrap()
}

#[test]
fn overlapping_profile_roots_are_rejected_before_creation() {
    let sandbox = Sandbox::new("exit 0");
    let root = sandbox.0.path().join("profiles");
    fs::create_dir(&root).unwrap();
    let alias = sandbox.0.path().join("alias");
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    for dir in [alias.clone(), alias.join("nested")] {
        let out = sandbox
            .command(&["add", "claude:work"])
            .env("CX_CLAUDE_PROFILES_DIR", dir)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("separate profile directories"));
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn picker_targets_the_chosen_provider_when_names_match() {
    let sandbox = Sandbox::new(r#"[ "$*" = login ] || echo codex"#);
    sandbox.install("claude", CLAUDE);
    let select_claude = [("Claude Code", b'j'), ("Claude Code", b'\r')];
    assert!(
        in_terminal(&sandbox, &["add", "work"], &[("Claude Code", b'\r')])
            .status
            .success()
    );
    assert!(in_terminal(&sandbox, &["add", "work"], &select_claude)
        .status
        .success());

    let home = sandbox.0.path().join(".claude-profiles/work");
    let output = in_terminal(&sandbox, &["work", "two words"], &select_claude);
    assert_eq!(
        output.stdout,
        format!("{}\ntwo words\n", home.canonicalize().unwrap().display()).as_bytes()
    );
    assert_eq!(
        in_terminal(&sandbox, &["work"], &[("Claude Code", b'\r')]).stdout,
        b"codex\n"
    );
    assert!(in_terminal(&sandbox, &["login", "work"], &select_claude)
        .status
        .success());
    assert_eq!(
        fs::read_to_string(home.join("logins")).unwrap(),
        "login\nlogin\n"
    );

    let confirm = [
        select_claude[0],
        select_claude[1],
        ("Remove claude:work", b'y'),
    ];
    fs::write(home.join("block-logout"), "").unwrap();
    assert!(!in_terminal(&sandbox, &["remove", "work"], &confirm)
        .status
        .success());
    fs::remove_file(home.join("block-logout")).unwrap();
    assert!(in_terminal(&sandbox, &["remove", "work"], &confirm)
        .status
        .success());
    assert!(!home.exists());
    assert_eq!(sandbox.run(&["work"]).stdout, b"codex\n");
}

#[test]
fn stale_confirmation_preserves_recreated_account() {
    let sandbox = Sandbox::new(
        r#"
        case "$1" in
            login) echo login >> "$CODEX_HOME/history" ;;
            logout) echo logout >> "$HOME/logouts" ;;
        esac"#,
    );
    let name = "codex:work";
    assert!(sandbox.run(&["add", name]).status.success());
    let steps = [("Remove codex:work", b'y')];
    let stale = before_terminal_key(&sandbox, &["remove", name], &steps, |_| {
        assert!(in_terminal(&sandbox, &["remove", name], &steps)
            .status
            .success());
        assert!(sandbox.run(&["add", name]).status.success());
    });
    assert!(!stale.status.success());
    assert_eq!(
        fs::read_to_string(sandbox.0.path().join("logouts")).unwrap(),
        "logout\n"
    );
    assert!(sandbox.0.path().join("profiles/work/history").is_file());
}

#[test]
fn credential_directory_is_stable_across_aliases_and_casing() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install(
        "claude",
        r#"
        case "$*" in
            "auth status --json") echo '{"loggedIn":true,"authMethod":"claude.ai"}' ;;
            *) echo "$CLAUDE_CONFIG_DIR" >> "$HOME/paths" ;;
        esac"#,
    );
    let root = sandbox.0.path().join(".claude-profiles");
    let home = root.join("Work");
    assert!(sandbox.run(&["add", "claude:Work"]).status.success());
    let alias = sandbox.0.path().join("alias");
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    let name = if home.with_file_name("WORK").is_dir() {
        "WORK"
    } else {
        "Work"
    };
    assert!(sandbox
        .command(&["login", name])
        .env("CX_CLAUDE_PROFILES_DIR", alias)
        .output()
        .unwrap()
        .status
        .success());
    std::os::unix::fs::symlink(&home, root.join("link")).unwrap();
    assert!(sandbox.run(&["link"]).status.success());
    assert!(in_terminal(
        &sandbox,
        &["remove", "link"],
        &[("Remove claude:link", b'y')]
    )
    .status
    .success());
    assert!(home.is_dir());
    assert!(!root.join("link").exists());
    let expected = home.canonicalize().unwrap();
    assert!(
        in_terminal(&sandbox, &["remove", name], &[("Remove claude:", b'y')])
            .status
            .success()
    );
    assert_eq!(
        fs::read_to_string(sandbox.0.path().join("paths")).unwrap(),
        format!("{}\n", expected.display()).repeat(4)
    );
}

#[test]
fn unavailable_executable_cannot_create_an_ambiguous_shortcut() {
    let sandbox = Sandbox::new(r#"[ "$*" = login ] || echo codex"#);
    assert!(sandbox.run(&["add", "codex:work"]).status.success());
    for attempt in 0..2 {
        if attempt == 1 {
            fs::write(sandbox.0.path().join("claude"), "not executable").unwrap();
        }
        let output = sandbox.run(&["add", "claude:work"]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("PATH"));
        assert!(!sandbox.0.path().join(".claude-profiles").exists());
        assert_eq!(sandbox.run(&["work"]).stdout, b"codex\n");
    }
}

#[test]
fn configured_provider_works_without_home() {
    let sandbox = Sandbox::new(r#"[ "$*" = login ] || echo codex"#);
    let run = |args: &[&str]| sandbox.command(args).env_remove("HOME").output().unwrap();
    assert!(run(&["add", "work"]).status.success());
    assert_eq!(run(&["work"]).stdout, b"codex\n");
    assert!(String::from_utf8_lossy(&run(&["list"]).stdout).contains("work"));
    assert!(!run(&["claude:work"]).status.success());
}

#[test]
fn forwards_non_utf8_arguments_to_both_providers() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let script = r#"case "$*" in
        login|"auth login") ;;
        "auth status --json") echo '{"loggedIn":true,"authMethod":"claude.ai"}' ;;
        *) for last; do :; done; printf '%s' "$last" ;;
    esac"#;
    let sandbox = Sandbox::new(script);
    sandbox.install("claude", script);
    let raw = b"file-\xff.txt";
    for name in ["codex:work", "claude:work"] {
        assert!(sandbox.run(&["add", name]).status.success());
        let output = sandbox
            .command(&[name])
            .arg(OsStr::from_bytes(raw))
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, raw);
    }
    let invalid = sandbox
        .command(&["login"])
        .arg(OsStr::from_bytes(raw))
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(1));
}

#[test]
fn claude_status_uses_launch_settings_and_respects_end_of_options() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install("claude",r#"
        case "$*" in
            'auth login') ;;
            'auth status --json') echo '{"loggedIn":true,"authMethod":"claude.ai"}' ;;
            '--setting-sources user --settings custom config --bare auth status --json'|'--settings=custom --restricted --safe-mode auth status --json')
                echo '{"loggedIn":true,"authMethod":"api_key"}' ;;
            *) printf '%s\n' "$@" ;;
        esac"#);
    assert!(sandbox.run(&["add", "claude:test"]).status.success());
    for args in [
        vec![
            "--setting-sources",
            "user",
            "-p",
            "--settings",
            "custom config",
            "--bare",
            "prompt",
        ],
        vec![
            "--settings=custom",
            "--restricted",
            "--safe-mode",
            "-p",
            "prompt",
        ],
        vec!["--", "--settings=custom"],
    ] {
        let output = sandbox.command(&["test"]).args(&args).output().unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            args
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stderr).contains("api_key"),
            args[0] != "--"
        );
    }
    let literal = sandbox.run(&[
        "test",
        "--append-system-prompt",
        "--settings=custom",
        "hello",
    ]);
    assert!(literal.status.success());
    assert!(String::from_utf8_lossy(&literal.stderr).contains("Could not determine"));
    assert_eq!(
        literal.stdout,
        b"--append-system-prompt\n--settings=custom\nhello\n"
    );
}

#[test]
fn relogin_through_an_alias_locks_its_target_until_login_finishes() {
    use nix::errno::Errno;
    use nix::fcntl::{Flock, FlockArg};
    use std::io::{BufRead, BufReader, Write};

    let sandbox = Sandbox::new(
        r#"
        if [ "$1" = login ] && [ -f "$CODEX_HOME/wait" ]; then
            echo ready
            read -r finish
        fi"#,
    );
    assert!(sandbox.run(&["add", "work"]).status.success());
    let root = sandbox.0.path().join("profiles");
    fs::write(root.join("work/wait"), "").unwrap();
    std::os::unix::fs::symlink(root.join("work"), root.join("alias")).unwrap();
    let mut login = sandbox
        .command(&["login", "alias"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(login.stdout.as_mut().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready, "ready\n");
    let lock = fs::File::open(root.join(".cx-lock-work")).unwrap();
    assert!(matches!(
        Flock::lock(lock, FlockArg::LockExclusiveNonblock),
        Err((_, Errno::EWOULDBLOCK))
    ));
    login.stdin.take().unwrap().write_all(b"finish\n").unwrap();
    assert!(login.wait().unwrap().success());
    assert!(in_terminal(
        &sandbox,
        &["remove", "work"],
        &[("Remove codex:work", b'y')]
    )
    .status
    .success());
}

#[test]
fn dangling_alias_can_be_removed_without_shadowing_a_working_profile() {
    let sandbox = Sandbox::new("echo codex");
    let claude = sandbox.0.path().join(".claude-profiles");
    fs::create_dir(&claude).unwrap();
    std::os::unix::fs::symlink(claude.join("gone"), claude.join("work")).unwrap();
    assert!(sandbox.run(&["add", "codex:work"]).status.success());
    assert_eq!(sandbox.run(&["work"]).stdout, b"codex\n");
    assert!(in_terminal(
        &sandbox,
        &["remove", "claude:work"],
        &[("Remove claude:work", b'y')]
    )
    .status
    .success());
    assert!(!claude.join("work").is_symlink());
    assert_eq!(sandbox.run(&["work"]).stdout, b"codex\n");
}

#[test]
fn management_commands_reject_extra_arguments_before_acting() {
    let sandbox = Sandbox::new("exit 0");
    for args in [
        vec!["add", "first", "second"],
        vec!["login", "first", "second"],
        vec!["remove", "first", "second"],
        vec!["list", "first"],
    ] {
        let output = sandbox.run(&args);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("usage: cx"));
    }
    assert!(!sandbox.0.path().join("profiles").exists());
}

const PLAIN_CLAUDE: &str = r#"
    case "$*" in
        "auth login"|"auth logout") ;;
        "auth status --json")
            if [ -n "${CLAUDE_CONFIG_DIR:-}" ] || [ -f "$HOME/signed-in" ]; then
                echo '{"loggedIn":true,"authMethod":"claude.ai"}'
            else
                echo '{"loggedIn":false,"authMethod":"none"}'; exit 1
            fi ;;
        *) printf '%s\n' "${CLAUDE_CONFIG_DIR:-own}" "$@" ;;
    esac
"#;

impl Sandbox {
    fn plain(&self, tool: &str, args: &[&str]) -> Command {
        let root = self.0.path();
        let shims = root.join(".local/share/cx/bin");
        let path = std::env::join_paths([shims.as_path(), root]).unwrap();
        let program = if shims.join(tool).exists() {
            shims.join(tool)
        } else {
            root.join(tool)
        };
        let mut command = Command::new(program);
        command
            .args(args)
            .env_clear()
            .env("PATH", path)
            .env("HOME", root)
            .env("CX_PROFILES_DIR", root.join("profiles"))
            .stdin(Stdio::null());
        command
    }

    fn opened_by(&self, tool: &str) -> String {
        let output = self.plain(tool, &[]).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn claude_home(&self, entry: &str) -> String {
        let home = self.0.path().join(".claude-profiles").join(entry);
        home.canonicalize().unwrap().display().to_string()
    }
}

#[test]
fn codex_reads_a_piped_prompt_without_a_terminal() {
    use std::io::Write;
    let sandbox = Sandbox::new(r#"[ "$*" = login ] || { printf '%s\n' "$@"; /bin/cat; }"#);
    assert!(sandbox.run(&["add", "work"]).status.success());
    let mut child = sandbox
        .command(&["work", "review this"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"diff\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.stdout, b"exec\nreview this\ndiff\n");
    assert_eq!(sandbox.run(&["work", "mcp", "list"]).stdout, b"mcp\nlist\n");
}

#[test]
fn rename_keeps_the_directory_that_holds_the_sign_in() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install("claude", CLAUDE);
    for name in ["claude:work", "claude:other"] {
        assert!(sandbox.run(&["add", name]).status.success());
    }
    assert!(sandbox.run(&["default", "work"]).status.success());
    let home = sandbox.claude_home("work");

    for name in ["other", "a/b", "list", "codex:office"] {
        assert!(!sandbox.run(&["rename", "work", name]).status.success());
    }
    assert!(sandbox.run(&["rename", "work", "office"]).status.success());
    assert!(!sandbox.run(&["work"]).status.success());
    let launched = sandbox.run(&["office"]);
    assert_eq!(launched.stdout, format!("{home}\n").as_bytes());
    assert_eq!(sandbox.opened_by("claude"), home);
    let list = String::from_utf8(sandbox.run(&["list"]).stdout).unwrap();
    assert!(list.contains("office") && !list.contains("work"));

    assert!(sandbox.run(&["add", "claude:work"]).status.success());
    let reused = String::from_utf8(sandbox.run(&["work"]).stdout).unwrap();
    assert_eq!(reused.trim(), sandbox.claude_home("work-2"));
    assert!(!sandbox.run(&["rename", "office", "work"]).status.success());

    assert!(in_terminal(
        &sandbox,
        &["remove", "work"],
        &[("Remove claude:work", b'y')]
    )
    .status
    .success());
    assert!(sandbox.run(&["rename", "office", "work"]).status.success());
    assert_eq!(
        sandbox.run(&["work"]).stdout,
        format!("{home}\n").as_bytes()
    );
}

#[test]
fn renaming_a_linked_default_account_keeps_it_the_default() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install("claude", PLAIN_CLAUDE);
    assert!(sandbox.run(&["add", "claude:work"]).status.success());
    let root = sandbox.0.path().join(".claude-profiles");
    std::os::unix::fs::symlink(root.join("work"), root.join("link")).unwrap();
    assert!(sandbox.run(&["default", "link"]).status.success());
    assert!(!sandbox.run(&["rename", "link", "work"]).status.success());
    assert!(sandbox.run(&["rename", "link", "alias"]).status.success());
    assert!(!root.join("link").is_symlink() && root.join("alias").is_symlink());
    assert_eq!(sandbox.opened_by("claude"), sandbox.claude_home("work"));
}

#[test]
fn plain_command_opens_the_default_account() {
    let sandbox = Sandbox::new("echo codex");
    sandbox.install("claude", PLAIN_CLAUDE);
    fs::write(sandbox.0.path().join("signed-in"), "").unwrap();
    for name in ["claude:work", "claude:home"] {
        assert!(sandbox.run(&["add", name]).status.success());
    }
    assert_eq!(sandbox.opened_by("claude"), "own");
    assert!(!sandbox.run(&["claude"]).status.success());

    assert!(sandbox.run(&["default", "work"]).status.success());
    let work = sandbox.claude_home("work");
    let output = sandbox.plain("claude", &["-p", "two words"]).output();
    assert_eq!(
        output.unwrap().stdout,
        format!("{work}\n-p\ntwo words\n").as_bytes()
    );
    assert_eq!(
        sandbox.run(&["claude"]).stdout,
        format!("{work}\n").as_bytes()
    );
    let nested = sandbox
        .plain("claude", &[])
        .env("CLAUDE_CONFIG_DIR", "/elsewhere")
        .output()
        .unwrap();
    assert_eq!(nested.stdout, b"/elsewhere\n");
    assert_eq!(sandbox.opened_by("codex"), "codex");

    assert!(sandbox.run(&["default", "home"]).status.success());
    assert_eq!(sandbox.opened_by("claude"), sandbox.claude_home("home"));
    assert!(in_terminal(
        &sandbox,
        &["remove", "home"],
        &[("Remove claude:home", b'y')]
    )
    .status
    .success());
    assert_eq!(sandbox.opened_by("claude"), "own");

    assert!(sandbox.run(&["default", "work"]).status.success());
    let root = sandbox.0.path().join(".claude-profiles");
    fs::rename(root.join("work"), root.join("moved")).unwrap();
    let missing = sandbox.plain("claude", &[]).output().unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("cx default claude:<name>"));
    assert!(sandbox
        .run(&["default", "--reset", "claude"])
        .status
        .success());
    assert_eq!(sandbox.opened_by("claude"), "own");
}

#[test]
fn first_account_becomes_the_default_only_without_an_existing_sign_in() {
    for signed_in in [false, true] {
        let sandbox = Sandbox::new("exit 99");
        sandbox.install("claude", PLAIN_CLAUDE);
        if signed_in {
            fs::write(sandbox.0.path().join("signed-in"), "").unwrap();
        }
        assert!(sandbox.run(&["add", "claude:work"]).status.success());
        let expected = if signed_in {
            "own".to_owned()
        } else {
            sandbox.claude_home("work")
        };
        assert_eq!(sandbox.opened_by("claude"), expected);
    }
}

#[test]
fn default_updates_the_shell_startup_file_once() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install("claude", CLAUDE);
    assert!(sandbox.run(&["add", "claude:work"]).status.success());
    let startup = sandbox.0.path().join(".zshrc");
    fs::write(&startup, "export EDITOR=vi").unwrap();
    let choose = || {
        let mut command = sandbox.command(&["default", "work"]);
        command.env("SHELL", "/bin/zsh");
        command
    };
    let line = "export PATH=\"$HOME/.local/share/cx/bin:$PATH\"";
    let scripted = choose().output().unwrap();
    assert!(String::from_utf8_lossy(&scripted.stdout).contains(line));
    assert_eq!(fs::read_to_string(&startup).unwrap(), "export EDITOR=vi");

    assert!(drive_terminal(choose(), &[(".zshrc", b'y')], |_| {})
        .status
        .success());
    let updated = fs::read_to_string(&startup).unwrap();
    assert!(updated.starts_with("export EDITOR=vi\n") && updated.contains(line));
    assert!(drive_terminal(choose(), &[], |_| {}).status.success());
    assert_eq!(fs::read_to_string(&startup).unwrap(), updated);
}

#[test]
fn an_unreadable_profile_does_not_hide_the_others() {
    let sandbox = Sandbox::new("exit 0");
    assert!(sandbox.run(&["add", "work"]).status.success());
    let locked = sandbox.0.path().join("profiles/locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let list = sandbox.run(&["list"]);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(list.status.success());
    let list = String::from_utf8(list.stdout).unwrap();
    assert!(list.contains("work") && list.contains("locked"));
}

#[test]
fn copied_account_names_are_never_resolved_silently() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install("claude", CLAUDE);
    assert!(sandbox.run(&["add", "claude:work"]).status.success());
    assert!(sandbox.run(&["rename", "work", "office"]).status.success());
    let root = sandbox.0.path().join(".claude-profiles");
    fs::create_dir(root.join("backup")).unwrap();
    fs::copy(root.join("work/.cx-name"), root.join("backup/.cx-name")).unwrap();
    for args in [vec!["office"], vec!["remove", "office"]] {
        let output = sandbox.run(&args);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(error.contains("backup") && error.contains("work"));
    }
}

#[test]
fn retried_first_sign_in_becomes_the_default_unless_reset() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install(
        "claude",
        &format!(
            r#"if [ "$*" = "auth login" ] && [ ! -f "$HOME/online" ]; then exit 1; fi
            {PLAIN_CLAUDE}"#
        ),
    );
    assert!(!sandbox.run(&["add", "claude:work"]).status.success());
    assert_eq!(sandbox.opened_by("claude"), "own");
    fs::write(sandbox.0.path().join("online"), "").unwrap();
    assert!(sandbox.run(&["login", "work"]).status.success());
    assert_eq!(sandbox.opened_by("claude"), sandbox.claude_home("work"));

    let reset = sandbox.run(&["default", "--reset", "claude"]);
    assert!(reset.status.success());
    assert!(sandbox.run(&["login", "work"]).status.success());
    assert_eq!(sandbox.opened_by("claude"), "own");
}

#[test]
fn launcher_survives_an_upgrade_behind_a_stable_link() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install("claude", PLAIN_CLAUDE);
    fs::write(sandbox.0.path().join("signed-in"), "").unwrap();
    assert!(sandbox.run(&["add", "claude:work"]).status.success());
    let stable = sandbox.0.path().join("cx");
    let versions = ["cx-1", "cx-2"].map(|name| sandbox.0.path().join(name));
    for version in &versions {
        fs::copy(env!("CARGO_BIN_EXE_cx"), version).unwrap();
    }
    std::os::unix::fs::symlink(&versions[0], &stable).unwrap();
    let mut choose = Command::new(&stable);
    choose
        .args(["default", "work"])
        .env_clear()
        .env("PATH", sandbox.0.path())
        .env("HOME", sandbox.0.path());
    assert!(choose.output().unwrap().status.success());

    fs::remove_file(&stable).unwrap();
    std::os::unix::fs::symlink(&versions[1], &stable).unwrap();
    fs::remove_file(&versions[0]).unwrap();
    let launcher = sandbox.0.path().join(".local/share/cx/bin/claude");
    assert!(launcher.exists());
    assert_eq!(sandbox.opened_by("claude"), sandbox.claude_home("work"));
}

#[test]
fn removal_keeps_a_default_chosen_while_it_was_signing_out() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install(
        "claude",
        &format!(
            r#"if [ "$*" = "auth logout" ]; then "$CX" default claude:next > /dev/null; exit; fi
            {PLAIN_CLAUDE}"#
        ),
    );
    for name in ["claude:work", "claude:next"] {
        assert!(sandbox.run(&["add", name]).status.success());
    }
    assert!(sandbox.run(&["default", "work"]).status.success());
    let mut remove = sandbox.command(&["remove", "work"]);
    remove.env("CX", env!("CARGO_BIN_EXE_cx"));
    assert!(
        drive_terminal(remove, &[("Remove claude:work", b'y')], |_| {})
            .status
            .success()
    );
    assert_eq!(sandbox.opened_by("claude"), sandbox.claude_home("next"));
}

#[test]
fn new_account_does_not_inherit_a_missing_default() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install("claude", PLAIN_CLAUDE);
    assert!(sandbox.run(&["add", "claude:work"]).status.success());
    assert!(sandbox.run(&["default", "work"]).status.success());
    assert!(sandbox.run(&["rename", "work", "office"]).status.success());
    fs::remove_dir_all(sandbox.0.path().join(".claude-profiles/work")).unwrap();
    assert!(sandbox.run(&["add", "claude:work"]).status.success());
    let plain = sandbox.plain("claude", &[]).output().unwrap();
    assert!(!plain.status.success());
    assert!(String::from_utf8_lossy(&plain.stderr).contains("no longer exists"));
    assert!(sandbox.run(&["default", "work"]).status.success());
    assert_eq!(sandbox.opened_by("claude"), sandbox.claude_home("work-2"));
}

#[test]
fn linked_accounts_keep_the_default_consistent() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install("claude", PLAIN_CLAUDE);
    for name in ["claude:work", "claude:other"] {
        assert!(sandbox.run(&["add", name]).status.success());
    }
    let root = sandbox.0.path().join(".claude-profiles");
    std::os::unix::fs::symlink(root.join("other"), root.join("link")).unwrap();
    let typed = if root.join("LINK").is_symlink() {
        "LINK"
    } else {
        "link"
    };
    assert!(sandbox.run(&["default", typed]).status.success());
    assert!(sandbox.run(&["rename", "link", "alias"]).status.success());
    assert_eq!(sandbox.opened_by("claude"), sandbox.claude_home("other"));

    assert!(sandbox.run(&["default", "work"]).status.success());
    fs::remove_dir_all(root.join("work")).unwrap();
    assert!(!sandbox.run(&["rename", "alias", "work"]).status.success());
    let plain = sandbox.plain("claude", &[]).output().unwrap();
    assert!(!plain.status.success());
}

#[test]
fn failed_removal_keeps_a_renamed_account_reachable() {
    let sandbox = Sandbox::new("exit 0");
    assert!(sandbox.run(&["add", "work"]).status.success());
    assert!(sandbox.run(&["rename", "work", "office"]).status.success());
    let stuck = sandbox.0.path().join("profiles/work/stuck");
    fs::create_dir(&stuck).unwrap();
    fs::write(stuck.join("file"), "").unwrap();
    fs::set_permissions(&stuck, fs::Permissions::from_mode(0o500)).unwrap();
    let steps = [("Remove codex:office", b'y')];
    let failed = in_terminal(&sandbox, &["remove", "office"], &steps);
    fs::set_permissions(&stuck, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!failed.status.success());
    let retried = in_terminal(&sandbox, &["remove", "office"], &steps);
    assert!(retried.status.success());
    assert!(!sandbox.0.path().join("profiles/work").exists());
}

#[test]
fn reset_before_the_first_account_is_remembered() {
    let sandbox = Sandbox::new("exit 99");
    sandbox.install("claude", PLAIN_CLAUDE);
    let reset = sandbox.run(&["default", "--reset", "claude"]);
    assert!(reset.status.success());
    assert!(sandbox.run(&["add", "claude:work"]).status.success());
    assert_eq!(sandbox.opened_by("claude"), "own");
}

#[test]
fn problems_with_one_provider_do_not_affect_the_other() {
    let sandbox = Sandbox::new("exit 0");
    sandbox.install("claude", PLAIN_CLAUDE);
    for name in ["claude:work", "codex:gone"] {
        assert!(sandbox.run(&["add", name]).status.success());
        assert!(sandbox.run(&["default", name]).status.success());
    }
    let misconfigured = sandbox
        .plain("claude", &[])
        .env("CX_PROFILES_DIR", "")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(misconfigured.stdout).unwrap().trim(),
        sandbox.claude_home("work")
    );
    fs::remove_dir_all(sandbox.0.path().join("profiles/gone")).unwrap();
    let defaults = sandbox.run(&["default"]);
    let defaults = String::from_utf8(defaults.stdout).unwrap();
    assert!(defaults.contains("no longer exists") && defaults.contains("claude:work"));
}
