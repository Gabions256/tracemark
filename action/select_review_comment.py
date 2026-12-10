#!/usr/bin/env python3
"""Choose which pull-request comment the review action may update.

The action must not edit a comment just because the body starts with the
Tracemark marker. It updates the latest comment whose author is the account
the token is allowed to act as. Another person's matching comment is left
alone. When that account cannot be established, this script refuses and the
action must not change any comment.
"""

import argparse
import hmac
import json
import os
import re
import sys

MARKER = "<!-- tracemark-review -->"
# GitHub logins, including the "[bot]" suffix used by GitHub Apps.
OWNER = re.compile(r"^[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?(?:\[bot\])?$")
ACTIONS_BOT = "github-actions[bot]"
# Set by the action from the token it uses and from github.token.
# Neither value is written to stdout, stderr, or the comment list.
SUPPLIED_TOKEN = "TM_SUPPLIED_TOKEN"
DEFAULT_WORKFLOW_TOKEN = "TM_DEFAULT_WORKFLOW_TOKEN"


def valid_owner(login):
    return isinstance(login, str) and OWNER.fullmatch(login) is not None


def token_text(value):
    """Drop a trailing newline the runner may append to an action input.

    The comparison stays exact apart from that. A custom token does not
    become the workflow token by this.
    """
    if not isinstance(value, str):
        return ""
    return value.rstrip("\r\n")


def is_default_workflow_token(supplied, default):
    """True when the supplied token is the workflow's automatic token.

    Both values must be present. Two empty strings compare equal, and that
    is not identification. A custom token that fails `gh api user` stays
    unidentified.
    """
    supplied = token_text(supplied)
    default = token_text(default)
    if supplied == "" or default == "":
        return False
    return hmac.compare_digest(supplied, default)


def resolve_owner(login, supplied_token, default_token):
    """Return the account the token may edit, or None when that is unknown.

    A login that `gh api user` returned is used as itself. The
    github-actions[bot] account is used only when that lookup is empty and
    the supplied token is the default workflow token. A present login that
    is not a GitHub login is not guessed.
    """
    if valid_owner(login):
        return login
    if login in ("", None) and is_default_workflow_token(supplied_token, default_token):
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
    parser.add_argument("--comments", required=True)
    args = parser.parse_args(argv)
    # The action passes the two tokens in the environment. They are compared
    # and then dropped. This script never prints them.
    owner = resolve_owner(
        args.login,
        os.environ.get(SUPPLIED_TOKEN, ""),
        os.environ.get(DEFAULT_WORKFLOW_TOKEN, ""),
    )
    if owner is None:
        # No token characters. This distinguishes a bad login from a token
        # that is not the workflow token.
        supplied = token_text(os.environ.get(SUPPLIED_TOKEN, ""))
        default = token_text(os.environ.get(DEFAULT_WORKFLOW_TOKEN, ""))
        equal = bool(supplied) and bool(default) and hmac.compare_digest(supplied, default)
        if args.login == "":
            kind = "empty"
        elif valid_owner(args.login):
            kind = "valid"
        else:
            kind = "invalid"
        print(
            f"tracemark: comment owner unresolved login={kind} tokens_equal={int(equal)}",
            file=sys.stderr,
        )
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
