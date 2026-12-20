use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output, Stdio};
use tempfile::{tempdir, TempDir};

struct Sandbox(TempDir);

impl Sandbox {
    fn new(codex: &str) -> Self {
        let root = tempdir().unwrap();
        let program = root.path().join("codex");
        fs::write(&program, format!("#!/bin/sh\nset -eu\n{codex}\n")).unwrap();
        fs::set_permissions(program, fs::Permissions::from_mode(0o700)).unwrap();
        Self(root)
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
    assert!(String::from_utf8_lossy(&add.stderr).contains("cx login work"));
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
            vec!["–", "broken", "sign-in", "status", "unknown"],
            vec!["–", "old", "not", "signed", "in"],
            vec!["✓", "work", "signed", "in"],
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
