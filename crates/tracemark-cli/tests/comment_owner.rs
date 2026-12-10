//! The review action updates only a comment it is allowed to own.
//! These cases drive `action/select_review_comment.py`, which is what the
//! action runs. A matching marker on someone else's comment is not enough.

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../action/select_review_comment.py")
}

fn run(login: &str, actions: &str, comments: &str) -> (i32, String) {
    let file = tempfile_path();
    {
        let mut handle = std::fs::File::create(&file).unwrap();
        handle.write_all(comments.as_bytes()).unwrap();
    }
    let output = command()
        .arg(script())
        .arg("--login")
        .arg(login)
        .arg("--actions")
        .arg(actions)
        .arg("--comments")
        .arg(&file)
        .output()
        .expect("run selector");
    let _ = std::fs::remove_file(file);
    let code = output.status.code().unwrap_or(1);
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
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
fn updates_the_actions_own_comment() {
    let comments = format!("[{}]", comment(10, "github-actions[bot]", MARKER));
    let (code, id) = run("github-actions[bot]", "0", &comments);
    assert_eq!((code, id.as_str()), (0, "10"));
}

#[test]
fn leaves_another_participants_matching_comment_in_place() {
    let comments = format!("[{}]", comment(4, "octocat", MARKER));
    let (code, id) = run("github-actions[bot]", "1", &comments);
    assert_eq!(code, 0, "{id}");
    assert!(id.is_empty(), "would edit {id}");
}

#[test]
fn creates_when_no_owned_comment_exists() {
    let comments = format!(
        "[{},{}]",
        comment(4, "octocat", MARKER),
        comment(5, "github-actions[bot]", "a normal comment")
    );
    let (code, id) = run("github-actions[bot]", "1", &comments);
    assert_eq!(code, 0);
    assert!(id.is_empty(), "{id}");
}

#[test]
fn multiple_matches_update_only_the_latest_owned_comment() {
    let comments = format!(
        "[{},{},{}]",
        comment(1, "github-actions[bot]", MARKER),
        comment(2, "octocat", MARKER),
        comment(9, "github-actions[bot]", MARKER)
    );
    let (code, id) = run("github-actions[bot]", "0", &comments);
    assert_eq!((code, id.as_str()), (0, "9"));
}

#[test]
fn refuses_when_the_owner_cannot_be_established() {
    let comments = format!("[{}]", comment(3, "github-actions[bot]", MARKER));
    let (code, id) = run("", "0", &comments);
    assert_eq!(code, 2, "{id}");
    assert!(id.is_empty());
    let (code, id) = run("not a login", "1", &comments);
    assert_eq!(code, 2, "{id}");
    assert!(id.is_empty());
    let (code, id) = run("owner\"inject", "1", &comments);
    assert_eq!(code, 2, "{id}");
    assert!(id.is_empty());
}

#[test]
fn the_actions_token_may_use_the_bot_account_when_user_lookup_is_empty() {
    let comments = format!("[{}]", comment(8, "github-actions[bot]", MARKER));
    let (code, id) = run("", "1", &comments);
    assert_eq!((code, id.as_str()), (0, "8"));
}

#[test]
fn a_comment_with_no_author_is_not_owned() {
    let comments = r#"[{"id":7,"user":null,"body":"<!-- tracemark-review -->"}]"#;
    let (code, id) = run("github-actions[bot]", "1", comments);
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
    assert!(text.contains("[ \"$code\" -eq 2 ]"));
    assert!(text.contains("[!0-9]"));
}

#[test]
fn paginated_comment_lists_are_all_read() {
    let first = format!("[{}]", comment(1, "github-actions[bot]", MARKER));
    let second = format!("[{}]", comment(2, "github-actions[bot]", MARKER));
    let (code, id) = run("github-actions[bot]", "0", &format!("{first}\n{second}"));
    assert_eq!((code, id.as_str()), (0, "2"));
}
