# Tracemark quick guide

Tracemark maps a codebase and tells you how sure it is about each fact. Use it to understand code you didn't write, especially code from AI agents, and to check a change before you approve it.

Everything runs on your computer. Nothing is uploaded, and no AI is involved.

## 1. Install

- **Desktop app:** download the installer for your system from the [latest release](https://github.com/Gabions256/tracemark/releases/latest). The README's Install section explains the "unknown publisher" warnings you will see.
- **Command line:**
  - macOS and Linux: `brew install gabions256/tap/tracemark`
  - Any system: download the `tracemark-v<version>-<system>` archive from the release.

## 2. Understand a project (desktop app)

1. Click **Open project folder…** and choose your project. Tracemark indexes it in a few seconds and shows how many files, symbols and calls it found.
2. In **Find a symbol**, type part of a name: a function, class, method and so on.
3. Click a symbol. You see:
   - where it is (file and lines) and its signature;
   - **Calls:** what it calls;
   - **Called from:** what calls it.
4. Click any blue name to jump to that symbol. Follow the chain to see how the pieces connect.

## 3. Check a change before you approve it

1. Make or receive the change in your project (for example, let an AI agent edit it).
2. Open the **Review a change** tab. Leave `HEAD` to compare with your last commit, or type a branch such as `main`.
3. Click **Review**. The same screen also applies the change-guard policy committed at that baseline, when the project has one, and it shows the engineering evidence report. You get one of four recommendations:

| Recommendation | Meaning |
| --- | --- |
| **Request changes** | Something is broken for sure. For example, a deleted function is still called somewhere. |
| **Review carefully before approving** | A likely break. For example, a function's parameters changed but some callers were not updated. |
| **Approve after checking the listed items** | A wide reach. Many places call what changed. |
| **No rule flagged a risk** | The rules found nothing. That is not proof the change is correct. |

Every finding shows the exact file:line behind it. Open those places and check them. The same screen lists existing JavaScript and TypeScript tests the evidence connects to the change. None of those tests were executed. A listed test is not coverage and not proof the change is correct.

The screen also names the outcome code, says approval is no, and shows a source digest. That digest identifies bytes that were read. It does not prove who made the change, and `HEAD` does not describe uncommitted edits. **Save report on this computer** writes Markdown and JSON under `.tracemark/` in the project that is open. Opening another folder clears the report on screen first, so a save cannot write the previous project's report into the new folder. It does not upload them.

## 4. Read the evidence labels

| Label | How it is known | How much to trust it |
| --- | --- | --- |
| **syntax** | It is written in the source at that position. | A fact about the text. |
| **static analysis** | Worked out by a rule, for example matching an import to a file. | Usually right. The rule is stated. |
| **inferred** | Matched by name only, not type-checked. | A lead. Check it. |

Tracemark never says code works. It shows what is written, what is connected, and what changed.

## 5. The same from the command line

    tracemark scan .                              # index the current folder
    tracemark symbols list checkout               # find symbols by name
    tracemark graph dependents handleCheckout     # what calls it
    tracemark explain function handleCheckout     # its structure and limits
    tracemark review --base main                  # check a change
    tracemark evidence --base main                # one report, with source identity
    tracemark guard                               # allowed and protected paths
    tracemark tests --base HEAD                   # which existing tests to consider
    tracemark report --format html > report.html  # a page to share

Add `--json` to any command for machine-readable output.

## 6. On every pull request

Add the GitHub Action from the README's "On every pull request" section. Each pull request then gets one comment with the review, updated on every push.

## 7. With AI coding agents

Connect Tracemark so the agent can look things up instead of guessing:

    claude mcp add tracemark -- tracemark mcp --project /path/to/project

The agent can then find symbols, follow calls and review its own edits before calling them done. The README section "Use from AI coding agents" covers other agents.

## Limits to keep in mind

- Calls are linked by name. A call written as `x.f()` is followed only when `x` is `this` or `self`.
- Rust `Vec::new()` is not linked to a project function named `new`. A path call is linked only when that path is the owner of the symbol. `Self::f()` is linked only from a method.
- JSX such as `<Card />` is not a call. A React component used only in JSX shows no callers; that does not mean it is unused.
- Without architecture rules, `review` does not check imports. With rules, only relative JavaScript and TypeScript imports are checked. A deleted target is unresolved, not a pass.
- Change guard reads `.tracemark/policy.toml` from the baseline commit. A working-tree edit of that file does not authorise the change. A path inside the allowed list is not proof the change is correct. With no `--base`, the baseline is discovered from the repository. That is not independent owner approval, and enforce is not applied. A policy file in Git does not prove a person approved it.
- Architecture guard reads `architecture` rules from that same trusted file. It checks relative JavaScript and TypeScript imports, and it reads the index and the working tree separately. `require()`, a backslash or absolute specifier, an unresolved import, a Rust or Python file, a symlink (including an ancestor directory), and a policy with no rules are not passes. A removal is confirmed only when both copies were read or confirmed absent. Permission denied and other I/O errors are not absence. A non-UTF-8 path keeps the check incomplete. A passing rule is not proof the software is correct or secure. Only a newly introduced violation can block, and only when enforcement is applied.
- `tracemark tests` recommends existing JavaScript and TypeScript tests. It does not run them. A filename match is a heuristic, not a compiler result. Package names, aliases and `require()` are not resolved. A deleted or unreadable test stays visible and cannot be run. A specifier that names a missing file is a historical path match, not a current import. When no present test is recommended, that does not mean no tests are necessary.
- `tracemark evidence` composes the review, the guards and the test rows into one report. It does not re-decide them. Tests executed stays 0. The source digest is not a signature. A report saved before an edit is not evidence of the tree after that edit. The field list is in `docs/engineering/evidence-report.md`.
- Rust calls inside macros (`println!`, `assert!`) are not seen.
- `symbols`, `graph`, `explain` and `report` refuse a stale index, and they refuse an index that has never finished a scan. Scan again, or pass `--allow-stale` to read a finished scan that is now out of date. `--allow-stale` does not invent a scan that never happened.
- Rust and Python imports are not resolved to files.
- Renaming a symbol shows as one removed and one added.
- Supported languages: TypeScript, JavaScript (with JSX/TSX), Rust and Python.
