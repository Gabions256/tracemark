# Engineering evidence demonstration

This page describes one run of the checkout assignment in the evidence regression test. The Markdown and JSON beside this file are that run's report. They were not typed by hand. The commit id belongs to the temporary fixture, not to this repository. Another run gets another commit id, because the fixture commit is new each time. The policy digests below come from the policy text, so they stay the same when that text stays the same.

Nothing in the fixture was executed. Tests executed is 0. Runtime coverage was not measured.

## What the fixture did

The trusted baseline allows `src/checkout/**` and `tests/**`, protects `src/auth/**` and `src/db/**`, and has one architecture rule: checkout must not import the database.

After that commit, the run did all of the following:

- Staged a new `src/checkout/CheckoutService.ts` that imports `../db/DatabaseRepository` and `@app/audit`, and calls `import(name)`.
- Left a further unstaged line, `// worktree only`, in that same file. The staged blob and the working tree are not the same.
- Changed `src/auth/login.ts` in the working tree only. That path is protected.
- Replaced the working-tree `.tracemark/policy.toml` with a copy that allows `**`, protects nothing, and has no architecture rules. That copy was not applied.
- Deleted `tests/payment.test.ts` and staged the deletion. `src/checkout/CheckoutService.test.ts` is still present.

## What the report says

The files are `engineering-evidence.md` and `engineering-evidence.json`.

- Baseline trust is `pinned`. The requested baseline is the full commit id `b19dbb975ba1f4de70ad9390cc266d26290165f5`.
- HEAD is that same commit. `head_describes_worktree` is false. The tree is dirty.
- The applied policy digest is `0e5fe36c050d9805`. The working-tree policy digest is `a4f5e7eff6fa25b3`. They differ. `policy.applied` is `baseline`.
- Findings include `protected-path` on `src/auth/login.ts`, `policy-changed`, and `architecture-introduced` for `checkout-db`.
- `@app/audit` is unresolved. `import(name)` is incomplete. `placeOrder` has one linked caller. That link is a name match. The Markdown names the caller, `src/checkout/CheckoutService.test.ts:2:24`, and its evidence class, `inferred`.
- `CheckoutService.test.ts` is recommended and present. `tests/payment.test.ts` is recommended and `deleted`. It is a verification gap. It was not run.
- Outcome code is `review_carefully`. Approval is false. `no_violation_in_checked_scope` is false. Enforcement was not applied, because the policy mode is `warn`.
- The combined source digest for that report is `4928108a5495d252` (`fnv1a-64`, complete). `changed_during_generation` is false. `authenticates_owner` is false. `atomic_snapshot` is false.
- The index was stale at the start because the fixture had not been scanned. The report rescanned. The index is current for that rescan. That is not a snapshot of the whole read.

## The digest changes when a file changes

The same process then changed `src/auth/login.ts` from `return 2` to `return 3` and built the report again. The raw lines from that run are in `engineering-evidence-identity.txt`:

```
before 4928108a5495d252
after 9efa95ad0e43b210
head 839059fd265115a336a64150907e4fb4d017b9c4
```

HEAD did not change. The combined digest did. The first report is not evidence of the tree after that edit. The digest still does not authenticate a person.
