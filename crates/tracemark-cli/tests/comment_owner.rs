//! The review action updates only a comment it is allowed to own.
//!
//! These cases run `action/select_review_comment.py`, the same program
//! `action.yml` runs. Python 3 (`python3` or `python`) is required. The
//! tokens below are sentinels, not credentials. The script decides the
//! account by comparing `TM_SUPPLIED_TOKEN` with `TM_DEFAULT_WORKFLOW_TOKEN`.
//! A flag that means "this is GitHub Actions" is not accepted.

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../action/select_review_comment.py")
}

/// Stand-ins for the two token values. They never appear in the selector's output.
const DEFAULT_WORKFLOW: &str = "workflow-token-sentinel";
const CUSTOM: &str = "custom-token-sentinel";

fn run(login: &str, supplied: &str, default_token: &str, comments: &str) -> (i32, String) {
    let file = tempfile_path();
    {
        let mut handle = std::fs::File::create(&file).unwrap();
        handle.write_all(comments.as_bytes()).unwrap();
    }
    let output = command()
        .arg(script())
        .arg("--login")
        .arg(login)
        .arg("--comments")
        .arg(&file)
        .env_remove("TM_SUPPLIED_TOKEN")
        .env_remove("TM_DEFAULT_WORKFLOW_TOKEN")
        .env("TM_SUPPLIED_TOKEN", supplied)
        .env("TM_DEFAULT_WORKFLOW_TOKEN", default_token)
        .output()
        .expect("run selector");
    let _ = std::fs::remove_file(file);
    let code = output.status.code().unwrap_or(1);
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    for secret in [supplied, default_token] {
        if secret.is_empty() {
            continue;
        }
        assert!(!stdout.contains(secret), "selector printed a token");
        assert!(!stderr.contains(secret), "selector printed a token");
    }
    (code, stdout)
}

fn command() -> Command {
    for name in ["python3", "python"] {
        if Command::new(name)
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
        {
            return Command::new(name);
        }
    }
    panic!("python is required to test review-comment ownership");
}

fn tempfile_path() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(format!(
        "comments-{}-{:?}-{}.json",
        std::process::id(),
        std::thread::current().id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn comment(id: u64, login: &str, body: &str) -> String {
    format!(
        r#"{{"id":{id},"user":{{"login":"{login}"}},"body":{body}}}"#,
        body = serde_json::to_string(body).unwrap()
    )
}

const MARKER: &str = "<!-- tracemark-review -->\n### Tracemark review";

#[test]
fn default_workflow_token_with_unavailable_user_lookup_updates_the_bot_comment() {
    let comments = format!(
        "[{},{}]",
        comment(4, "octocat", MARKER),
        comment(8, "github-actions[bot]", MARKER)
    );
    let (code, id) = run("", DEFAULT_WORKFLOW, DEFAULT_WORKFLOW, &comments);
    assert_eq!((code, id.as_str()), (0, "8"));
}

#[test]
fn custom_token_with_a_valid_identity_updates_that_account() {
    let comments = format!(
        "[{},{}]",
        comment(8, "github-actions[bot]", MARKER),
        comment(11, "alice", MARKER)
    );
    let (code, id) = run("alice", CUSTOM, DEFAULT_WORKFLOW, &comments);
    assert_eq!((code, id.as_str()), (0, "11"));
}

#[test]
fn custom_token_with_unavailable_identity_changes_nothing() {
    let comments = format!("[{}]", comment(8, "github-actions[bot]", MARKER));
    let (code, id) = run("", CUSTOM, DEFAULT_WORKFLOW, &comments);
    assert_eq!(code, 2, "{id}");
    assert!(id.is_empty(), "{id}");
}

#[test]
fn custom_token_with_invalid_identity_changes_nothing() {
    let comments = format!("[{}]", comment(8, "github-actions[bot]", MARKER));
    for login in ["not a login", "owner\"inject", "github-actions[bot] "] {
        let (code, id) = run(login, CUSTOM, DEFAULT_WORKFLOW, &comments);
        assert_eq!(code, 2, "{login}: {id}");
        assert!(id.is_empty(), "{login}: {id}");
    }
}

#[test]
fn another_accounts_matching_comment_is_not_updated() {
    let comments = format!("[{}]", comment(4, "octocat", MARKER));
    let (code, id) = run("", DEFAULT_WORKFLOW, DEFAULT_WORKFLOW, &comments);
    assert_eq!(code, 0, "{id}");
    assert!(id.is_empty(), "would edit {id}");
    let (code, id) = run("alice", CUSTOM, DEFAULT_WORKFLOW, &comments);
    assert_eq!(code, 0, "{id}");
    assert!(id.is_empty(), "would edit {id}");
}

#[test]
fn multiple_matching_comments_update_only_the_latest_owned() {
    let comments = format!(
        "[{},{},{}]",
        comment(1, "github-actions[bot]", MARKER),
        comment(2, "octocat", MARKER),
        comment(9, "github-actions[bot]", MARKER)
    );
    let (code, id) = run("", DEFAULT_WORKFLOW, DEFAULT_WORKFLOW, &comments);
    assert_eq!((code, id.as_str()), (0, "9"));

    let comments = format!(
        "[{},{},{}]",
        comment(3, "alice", MARKER),
        comment(4, "octocat", MARKER),
        comment(12, "alice", MARKER)
    );
    let (code, id) = run("alice", CUSTOM, DEFAULT_WORKFLOW, &comments);
    assert_eq!((code, id.as_str()), (0, "12"));
}

#[test]
fn invalid_identity_is_not_the_bot_even_for_the_default_workflow_token() {
    let comments = format!("[{}]", comment(8, "github-actions[bot]", MARKER));
    let (code, id) = run("not a login", DEFAULT_WORKFLOW, DEFAULT_WORKFLOW, &comments);
    assert_eq!(code, 2, "{id}");
    assert!(id.is_empty(), "{id}");
}

#[test]
fn empty_token_values_are_not_the_default_workflow_token() {
    let comments = format!("[{}]", comment(8, "github-actions[bot]", MARKER));
    let (code, id) = run("", "", "", &comments);
    assert_eq!(code, 2, "{id}");
    assert!(id.is_empty(), "{id}");
    let (code, id) = run("", DEFAULT_WORKFLOW, "", &comments);
    assert_eq!(code, 2, "{id}");
    assert!(id.is_empty(), "{id}");
}

#[test]
fn a_trailing_newline_on_the_workflow_token_still_matches() {
    let comments = format!("[{}]", comment(8, "github-actions[bot]", MARKER));
    let supplied = format!("{DEFAULT_WORKFLOW}\n");
    let (code, id) = run("", &supplied, DEFAULT_WORKFLOW, &comments);
    assert_eq!((code, id.as_str()), (0, "8"));
    let custom = format!("{CUSTOM}\r\n");
    let (code, id) = run("", &custom, DEFAULT_WORKFLOW, &comments);
    assert_eq!(code, 2, "{id}");
    assert!(id.is_empty(), "{id}");
}

#[test]
fn an_actions_flag_cannot_select_the_bot() {
    let file = tempfile_path();
    {
        let mut handle = std::fs::File::create(&file).unwrap();
        let comments = format!("[{}]", comment(8, "github-actions[bot]", MARKER));
        handle.write_all(comments.as_bytes()).unwrap();
    }
    let output = command()
        .arg(script())
        .arg("--login")
        .arg("")
        .arg("--actions")
        .arg("1")
        .arg("--comments")
        .arg(&file)
        .env("TM_SUPPLIED_TOKEN", CUSTOM)
        .env("TM_DEFAULT_WORKFLOW_TOKEN", DEFAULT_WORKFLOW)
        .output()
        .expect("run selector");
    let _ = std::fs::remove_file(file);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(!stdout.contains('8'), "{stdout}");
    assert!(!stdout.contains(CUSTOM) && !stderr.contains(CUSTOM));
    assert!(!stdout.contains(DEFAULT_WORKFLOW) && !stderr.contains(DEFAULT_WORKFLOW));
}

#[test]
fn a_comment_with_no_author_is_not_owned() {
    let comments = r#"[{"id":7,"user":null,"body":"<!-- tracemark-review -->"}]"#;
    let (code, id) = run("", DEFAULT_WORKFLOW, DEFAULT_WORKFLOW, comments);
    assert_eq!(code, 0);
    assert!(id.is_empty(), "{id}");
}

#[test]
fn the_action_uses_the_owner_selector() {
    let action = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../action.yml");
    let text = std::fs::read_to_string(&action).unwrap();
    assert!(
        text.contains("action/select_review_comment.py"),
        "the action must call the owner selector"
    );
    assert!(
        !text.contains("startswith"),
        "a marker match without an owner must not select a comment"
    );
    assert!(!text.contains("--actions"));
    assert!(!text.contains("GITHUB_ACTIONS"));
    assert!(text.contains("TM_SUPPLIED_TOKEN:"));
    assert!(text.contains("TM_DEFAULT_WORKFLOW_TOKEN:"));
    assert!(!text.contains("echo \"$TM_SUPPLIED_TOKEN\""));
    assert!(!text.contains("echo \"$TM_DEFAULT_WORKFLOW_TOKEN\""));
    assert!(text.contains("[ \"$code\" -eq 2 ]"));
    assert!(text.contains("[!0-9]"));
    assert!(
        text.contains("user_status"),
        "a failed user lookup must not be treated as an identity"
    );
    let selector = std::fs::read_to_string(script()).unwrap();
    assert!(selector.contains("hmac.compare_digest"));
    assert!(!selector.contains("print(os.environ"));
    assert!(!selector.contains("print(supplied"));
    assert!(!selector.contains("print(default"));
}

#[test]
fn paginated_comment_lists_are_all_read() {
    let first = format!("[{}]", comment(1, "github-actions[bot]", MARKER));
    let second = format!("[{}]", comment(2, "github-actions[bot]", MARKER));
    let (code, id) = run(
        "",
        DEFAULT_WORKFLOW,
        DEFAULT_WORKFLOW,
        &format!("{first}\n{second}"),
    );
    assert_eq!((code, id.as_str()), (0, "2"));
}
