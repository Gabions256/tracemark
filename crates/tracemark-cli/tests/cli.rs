//! End-to-end checks of the `tracemark` binary.

use std::fs;
use std::path::Path;
use std::process::Command;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[test]
fn changes_outside_a_git_repository_fails_cleanly() {
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let root = tmp.join("cli-no-git");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.ts"), "function a() {}\n").unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["changes", "--project"])
        .arg(&root)
        // The temp dir sits inside this repository's checkout. Stop git
        // from finding that repository above the project.
        .env("GIT_CEILING_DIRECTORIES", tmp)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.starts_with("error: "), "{stderr}");
    assert!(
        stderr.contains("is not a commit in a git repository"),
        "{stderr}"
    );
}

#[test]
fn query_without_an_index_says_to_scan() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-no-index");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["symbols", "list", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("run `tracemark scan` first"));
}

#[test]
fn review_fail_on_sets_the_exit_code() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-review");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    fs::write(
        root.join("a.ts"),
        "export function gone() {}\nfunction main() { gone(); }\n",
    )
    .unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "base"]);
    fs::write(root.join("a.ts"), "function main() { gone(); }\n").unwrap();

    let run = |fail_on: &str| {
        Command::new(env!("CARGO_BIN_EXE_tracemark"))
            .args(["review", "--fail-on", fail_on, "--project"])
            .arg(&root)
            .output()
            .unwrap()
    };
    let blocked = run("blocker");
    assert_eq!(blocked.status.code(), Some(3));
    let stdout = String::from_utf8_lossy(&blocked.stdout);
    assert!(
        stdout.starts_with("Recommendation: Request changes"),
        "{stdout}"
    );
    assert!(stdout.contains("removed-still-called"));
    assert_eq!(run("never").status.code(), Some(0));
}

/// Sends each line to `tracemark mcp`, closes stdin, returns the replies.
fn mcp_session(root: &Path, lines: &[&str]) -> Vec<serde_json::Value> {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["mcp", "--project"])
        .arg(root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for line in lines {
        writeln!(stdin, "{line}").unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).expect("every stdout line is JSON-RPC"))
        .collect()
}

/// Parses the JSON a tool returned in its text content.
fn tool_json(reply: &serde_json::Value) -> serde_json::Value {
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn mcp_server_speaks_json_rpc_and_answers_with_evidence() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-mcp");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    fs::write(
        root.join("a.ts"),
        "export function helper() {}\nexport function gone() {}\nfunction main() { helper(); gone(); }\n",
    )
    .unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "base"]);
    // The agent's edit: `gone` deleted while still called.
    fs::write(
        root.join("a.ts"),
        "export function helper() {}\nfunction main() { helper(); gone(); }\n",
    )
    .unwrap();

    let replies = mcp_session(
        &root,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"tracemark_graph","arguments":{"symbol":"helper"}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"tracemark_review","arguments":{}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"tracemark_explain","arguments":{"name":"nope"}}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"no_such_tool","arguments":{}}}"#,
            r#"{"jsonrpc":"2.0","id":7,"method":"resources/list"}"#,
            "{not json",
            r#"{"jsonrpc":"2.0","id":8,"method":"ping"}"#,
        ],
    );
    // One reply per request with an id, plus the parse error. None for the notification.
    let ids: Vec<_> = replies.iter().map(|r| r["id"].clone()).collect();
    assert_eq!(
        ids,
        serde_json::json!([1, 2, 3, 4, 5, 6, 7, null, 8])
            .as_array()
            .unwrap()
            .clone()
    );

    let init = &replies[0]["result"];
    assert_eq!(init["protocolVersion"], "2025-03-26");
    assert_eq!(init["serverInfo"]["name"], "tracemark");
    assert!(init["instructions"].as_str().unwrap().contains("Inferred"));

    let names: Vec<_> = replies[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "tracemark_scan",
            "tracemark_symbols",
            "tracemark_graph",
            "tracemark_explain",
            "tracemark_changes",
            "tracemark_evidence",
            "tracemark_review",
            "tracemark_tests",
            "tracemark_guard"
        ]
    );

    let graph = tool_json(&replies[2]);
    assert_eq!(graph["edges"][0]["from"], "main");
    assert_eq!(graph["edges"][0]["evidence"], "Inferred");
    assert_eq!(graph["truncated"], false);

    let review = tool_json(&replies[3]);
    assert_eq!(review["recommendation"], "RequestChanges");
    assert_eq!(review["findings"][0]["rule"], "removed-still-called");

    // A failing tool is a result the agent can read, not a protocol error.
    assert_eq!(replies[4]["result"]["isError"], true);
    assert!(replies[4]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("no function or method named `nope`"));
    assert_eq!(replies[5]["error"]["code"], -32602);
    assert_eq!(replies[6]["error"]["code"], -32601);
    assert_eq!(replies[7]["error"]["code"], -32700);
    assert_eq!(replies[8]["result"], serde_json::json!({}));
}

#[test]
fn a_stale_index_is_refused_unless_the_caller_allows_it() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-stale");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.ts"), "export function alpha() {}\n").unwrap();

    let scan = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["scan", "--project"])
        .arg(&root)
        .status()
        .unwrap();
    assert!(scan.success());

    fs::write(root.join("a.ts"), "export function beta() {}\n").unwrap();

    let refused = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["symbols", "list", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("the index is stale"), "{stderr}");
    assert!(stderr.contains("changed: a.ts"), "{stderr}");
    assert!(stderr.contains("--allow-stale"), "{stderr}");
    assert!(!String::from_utf8_lossy(&refused.stdout).contains("alpha"));

    let allowed = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["symbols", "list", "--allow-stale", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let warning = String::from_utf8_lossy(&allowed.stderr);
    assert!(warning.contains("warning: the index is stale"), "{warning}");
    let stdout = String::from_utf8_lossy(&allowed.stdout);
    assert!(stdout.contains("alpha"), "{stdout}");
    assert!(!stdout.contains("beta"), "{stdout}");

    // JSON uses the same gate: a refusal prints no document, a warning stays on stderr.
    for args in [
        &["symbols", "list", "--json"][..],
        &["graph", "dependencies", "--json"],
        &["explain", "function", "alpha", "--json"],
        &["report", "--format", "json"],
    ] {
        let refused = Command::new(env!("CARGO_BIN_EXE_tracemark"))
            .args(args)
            .arg("--project")
            .arg(&root)
            .output()
            .unwrap();
        assert_eq!(refused.status.code(), Some(1), "{args:?}");
        assert!(
            refused.stdout.is_empty(),
            "{args:?} printed {}",
            String::from_utf8_lossy(&refused.stdout)
        );
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(stderr.contains("the index is stale"), "{args:?} {stderr}");
    }
}

#[test]
fn a_scanned_project_with_no_supported_files_can_be_queried() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-empty-scan");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "notes\n").unwrap();
    let scan = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["scan", "--json", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        scan.status.success(),
        "{}",
        String::from_utf8_lossy(&scan.stderr)
    );
    let summary: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    assert_eq!(summary["files"], 0);

    let symbols = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["symbols", "list", "--json", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        symbols.status.success(),
        "{}",
        String::from_utf8_lossy(&symbols.stderr)
    );
    let listed: serde_json::Value = serde_json::from_slice(&symbols.stdout).unwrap();
    assert_eq!(listed, serde_json::json!([]));

    fs::write(root.join("a.ts"), "function added() {}\n").unwrap();
    let allowed = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["symbols", "list", "--json", "--allow-stale", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    assert!(String::from_utf8_lossy(&allowed.stderr).contains("warning: the index is stale"));
    let listed: serde_json::Value = serde_json::from_slice(&allowed.stdout).unwrap();
    assert_eq!(listed, serde_json::json!([]));
}

#[test]
fn a_replaced_index_is_not_readable_with_allow_stale() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-replaced");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.ts"), "function alpha() {}\n").unwrap();
    let scan = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["scan", "--project"])
        .arg(&root)
        .status()
        .unwrap();
    assert!(scan.success());
    fs::write(root.join(".tracemark/index.db"), b"this is not sqlite").unwrap();

    let refused = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["symbols", "list", "--allow-stale", "--json", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(1));
    assert!(refused.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("no completed scan"), "{stderr}");
    assert_eq!(
        fs::read(root.join("a.ts")).unwrap(),
        b"function alpha() {}\n"
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_directory_is_a_warning_on_a_current_query() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-unreadable");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.ts"), "function alpha() {}\n").unwrap();
    let hidden = root.join("hidden");
    fs::create_dir(&hidden).unwrap();
    fs::write(hidden.join("b.ts"), "function beta() {}\n").unwrap();
    let mut blocked = fs::metadata(&hidden).unwrap().permissions();
    blocked.set_mode(0o000);
    fs::set_permissions(&hidden, blocked).unwrap();
    struct Restore(std::path::PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Ok(meta) = fs::metadata(&self.0) {
                let mut perms = meta.permissions();
                perms.set_mode(0o755);
                let _ = fs::set_permissions(&self.0, perms);
            }
        }
    }
    let _restore = Restore(hidden);

    let scan = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["scan", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        scan.status.success(),
        "{}",
        String::from_utf8_lossy(&scan.stderr)
    );
    let symbols = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["symbols", "list", "--json", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        symbols.status.success(),
        "{}",
        String::from_utf8_lossy(&symbols.stderr)
    );
    let stderr = String::from_utf8_lossy(&symbols.stderr);
    assert!(stderr.contains("may be incomplete"), "{stderr}");
    let stdout = String::from_utf8_lossy(&symbols.stdout);
    assert!(stdout.contains("alpha"), "{stdout}");
    assert!(!stdout.contains("beta"), "{stdout}");
}

#[cfg(unix)]
#[test]
fn mcp_says_when_a_rescan_could_not_read_a_path() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-mcp-unreadable");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.ts"), "export function alpha() {}\n").unwrap();
    let hidden = root.join("hidden");
    fs::create_dir(&hidden).unwrap();
    fs::write(hidden.join("b.ts"), "export function beta() {}\n").unwrap();
    let mut blocked = fs::metadata(&hidden).unwrap().permissions();
    blocked.set_mode(0o000);
    fs::set_permissions(&hidden, blocked).unwrap();
    struct Restore(std::path::PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Ok(meta) = fs::metadata(&self.0) {
                let mut perms = meta.permissions();
                perms.set_mode(0o755);
                let _ = fs::set_permissions(&self.0, perms);
            }
        }
    }
    let _restore = Restore(hidden);

    let replies = mcp_session(
        &root,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"tracemark_symbols","arguments":{}}}"#,
        ],
    );
    assert_eq!(replies[0]["result"]["isError"], false);
    let content = replies[0]["result"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 2, "{content:?}");
    let symbols: serde_json::Value =
        serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    let names: Vec<_> = symbols["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| symbol["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["alpha"]);
    let note = content[1]["text"].as_str().unwrap();
    assert!(note.starts_with("Incomplete:"), "{note}");
    assert!(note.contains("hidden"), "{note}");
}

fn git_repo(name: &str) -> std::path::PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    fs::create_dir_all(root.join(".tracemark")).unwrap();
    fs::write(
        root.join(".tracemark/policy.toml"),
        "version = 1\nmode = \"warn\"\nbaseline = \"HEAD\"\nprotected = [\"src/auth/**\"]\nallowed = [\"src/checkout/**\"]\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("src/auth")).unwrap();
    fs::write(
        root.join("src/auth/login.ts"),
        "export function login() {}\n",
    )
    .unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "base"]);
    root
}

#[test]
fn guard_outside_a_git_repository_fails_cleanly() {
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let root = tmp.join("cli-guard-no-git");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["guard", "--project"])
        .arg(&root)
        .env("GIT_CEILING_DIRECTORIES", tmp)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("is not a commit in a git repository"),
        "{stderr}"
    );
}

#[test]
fn guard_warn_exits_zero_enforce_exits_three_and_json_names_the_evidence() {
    let root = git_repo("cli-guard");
    fs::write(
        root.join("src/auth/login.ts"),
        "export function login() { return 1; }\n",
    )
    .unwrap();
    let warn = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["guard", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(
        warn.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&warn.stderr)
    );
    let text = String::from_utf8_lossy(&warn.stdout);
    assert!(text.contains("protected-path"), "{text}");
    assert!(text.contains("not proof"), "{text}");

    let json = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["guard", "--json", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(json.status.code(), Some(0));
    let report: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(report["trusted_policy"], true);
    assert_eq!(report["blocked"], false);
    assert_eq!(report["baseline_trust"], "discovered");
    assert_eq!(report["enforcement_applied"], false);
    assert_eq!(report["findings"][0]["evidence"], "StaticAnalysis");
    assert!(report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|finding| finding["rule"] == "protected-path"));

    fs::write(
        root.join(".tracemark/policy.toml"),
        "version = 1\nmode = \"enforce\"\nbaseline = \"HEAD\"\nprotected = [\"src/auth/**\"]\n",
    )
    .unwrap();
    // The working-tree mode is not the trusted mode. Commit it, then edit the file.
    let git = |args: &[&str]| {
        assert!(Command::new("git")
            .arg("-C")
            .arg(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .status()
            .unwrap()
            .success());
    };
    git(&["add", ".tracemark/policy.toml"]);
    git(&["commit", "-q", "-m", "enforce"]);
    fs::write(
        root.join("src/auth/login.ts"),
        "export function login() { return 2; }\n",
    )
    .unwrap();
    let discovered = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["guard", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(
        discovered.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&discovered.stderr)
    );
    let text = String::from_utf8_lossy(&discovered.stdout);
    assert!(text.contains("protected-path"), "{text}");
    assert!(text.contains("discovered"), "{text}");
    assert!(text.contains("enforcement not applied"), "{text}");
    let sha = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let sha = String::from_utf8(sha.stdout).unwrap();
    let sha = sha.trim();
    let pinned = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["guard", "--json", "--base", sha, "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(
        pinned.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&pinned.stderr)
    );
    let pinned: serde_json::Value = serde_json::from_slice(&pinned.stdout).unwrap();
    assert_eq!(pinned["baseline_trust"], "pinned");
    assert_eq!(pinned["enforcement_applied"], true);
    assert_eq!(pinned["blocked"], true);
    let supplied = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["guard", "--base", "HEAD", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(supplied.status.code(), Some(3));
}

#[test]
fn mcp_guard_reads_the_baseline_policy() {
    let root = git_repo("cli-mcp-guard");
    fs::write(root.join("src/sneak.ts"), "export function sneak() {}\n").unwrap();
    let replies = mcp_session(
        &root,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"tracemark_guard","arguments":{}}}"#,
        ],
    );
    assert!(replies[0]["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("uncommitted policy"));
    let report = tool_json(&replies[1]);
    assert_eq!(report["trusted_policy"], true);
    assert!(report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|finding| finding["rule"] == "outside-scope" && finding["path"] == "src/sneak.ts"));
}

#[test]
fn tests_command_reports_zero_executed() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-tests-command");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    fs::write(
        root.join("src/checkout.ts"),
        "export function placeOrder() { return 1; }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/billing.test.ts"),
        "import { placeOrder } from \"./checkout\";\n",
    )
    .unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "base"]);
    fs::write(
        root.join("src/checkout.ts"),
        "export function placeOrder() { return 2; }\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["tests", "--json", "--base", "HEAD", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["tests_executed"], 0);
    assert_eq!(report["test_results"], "not available");
    assert_eq!(report["runtime_coverage"], "not measured");
    let paths: Vec<_> = report["recommendations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["src/billing.test.ts"]);
    assert!(report["recommendations"][0]["test_name"].is_null());
}

#[test]
fn mcp_tests_does_not_execute_tests() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-mcp-tests");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    fs::write(
        root.join("src/checkout.ts"),
        "export function placeOrder() { return 1; }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/billing.test.ts"),
        "import { placeOrder } from \"./checkout\";\n",
    )
    .unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "base"]);
    fs::write(
        root.join("src/checkout.ts"),
        "export function placeOrder() { return 2; }\n",
    )
    .unwrap();
    let replies = mcp_session(
        &root,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"tracemark_tests","arguments":{"base":"HEAD"}}}"#,
        ],
    );
    let report = tool_json(&replies[1]);
    assert_eq!(report["tests_executed"], 0);
    assert_eq!(report["recommendations"][0]["path"], "src/billing.test.ts");
    assert!(report["recommendations"][0]["class"] == "linked");
}

#[test]
fn evidence_json_is_a_new_contract_and_review_json_stays() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-evidence");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/a.ts"), "export function a() { return 1; }\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "base"]);
    fs::write(root.join("src/a.ts"), "export function a() { return 2; }\n").unwrap();

    let review = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["review", "--json", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        review.status.success(),
        "{}",
        String::from_utf8_lossy(&review.stderr)
    );
    let review_json: serde_json::Value = serde_json::from_slice(&review.stdout).unwrap();
    assert!(review_json.get("schema_version").is_none());
    assert!(review_json.get("recommendation").is_some());

    let evidence = Command::new(env!("CARGO_BIN_EXE_tracemark"))
        .args(["evidence", "--json", "--save", "--project"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        evidence.status.success(),
        "{}",
        String::from_utf8_lossy(&evidence.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&evidence.stdout).unwrap();
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["outcome"]["approval"], false);
    assert_eq!(value["verification"]["tests_executed"], 0);
    assert_eq!(value["source"]["authenticates_owner"], false);
    assert_eq!(value["source"]["atomic_snapshot"], false);
    assert_eq!(value["baseline"]["head_describes_worktree"], false);
    assert!(value.get("quality_score").is_none());
    assert_eq!(
        value["review"]["recommendation"],
        review_json["recommendation"]
    );
    let saved = root.join(".tracemark/engineering-report.json");
    assert!(saved.is_file());
    assert!(root.join(".tracemark/engineering-report.md").is_file());
    let on_disk: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(saved).unwrap()).unwrap();
    assert_eq!(on_disk["schema_version"], 1);
}
