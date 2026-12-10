#!/usr/bin/env python3
"""Choose which pull-request comment the review action may update.

The action must not edit a comment just because the body starts with the
Tracemark marker. It updates the latest comment whose author is the account
the token is allowed to act as. Another person's matching comment is left
alone. When that account cannot be established, this script refuses and the
action must not change any comment.
"""

import argparse
import json
import re
import sys

MARKER = "<!-- tracemark-review -->"
# GitHub logins, including the "[bot]" suffix used by GitHub Apps.
OWNER = re.compile(r"^[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?(?:\[bot\])?$")
ACTIONS_BOT = "github-actions[bot]"


def valid_owner(login):
    return isinstance(login, str) and OWNER.fullmatch(login) is not None


def resolve_owner(login, actions):
    """Return the account the token may edit, or None when that is unknown.

    An empty login is what `gh api user` returns for the default
    GITHUB_TOKEN, which always comments as github-actions[bot]. A login that
    is present but not a GitHub login is not guessed, even inside Actions.
    """
    if valid_owner(login):
        return login
    if login in ("", None) and actions:
        return ACTIONS_BOT
    return None


def load_comments(text):
    """Read one or more JSON values, as `gh api --paginate` writes them."""
    decoder = json.JSONDecoder()
    index = 0
    length = len(text)
    comments = []
    while index < length:
        while index < length and text[index].isspace():
            index += 1
        if index >= length:
            break
        value, end = decoder.raw_decode(text, index)
        index = end
        if isinstance(value, list):
            comments.extend(value)
        elif isinstance(value, dict):
            comments.append(value)
    return comments


def select_owned_comment(comments, owner):
    """Return the id to update, or None when a new comment should be created.

    Raises ValueError when `owner` is not an established login. Callers must
    not update or create a comment in that case.
    """
    if not valid_owner(owner):
        raise ValueError("review comment owner is not established")
    chosen = None
    for comment in comments:
        if not isinstance(comment, dict):
            continue
        user = comment.get("user")
        if not isinstance(user, dict) or user.get("login") != owner:
            continue
        body = comment.get("body")
        if not isinstance(body, str) or not body.startswith(MARKER):
            continue
        comment_id = comment.get("id")
        if isinstance(comment_id, bool) or not isinstance(comment_id, int):
            continue
        if comment_id < 1:
            continue
        chosen = comment_id
    return chosen


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--login", default="")
    parser.add_argument("--actions", choices=("0", "1"), required=True)
    parser.add_argument("--comments", required=True)
    args = parser.parse_args(argv)
    owner = resolve_owner(args.login, args.actions == "1")
    if owner is None:
        return 2
    with open(args.comments, encoding="utf-8") as handle:
        text = handle.read()
    if not text.strip():
        comments = []
    else:
        try:
            comments = load_comments(text)
        except json.JSONDecodeError:
            return 3
    try:
        chosen = select_owned_comment(comments, owner)
    except ValueError:
        return 2
    if chosen is not None:
        print(chosen)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
