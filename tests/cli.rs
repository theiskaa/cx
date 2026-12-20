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
    let mut child = sandbox
        .command(args)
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
            panic!("cx {args:?} did not finish");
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
        *) printf '%s' "$1" ;;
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
