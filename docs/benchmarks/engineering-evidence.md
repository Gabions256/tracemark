### Tracemark review: Review carefully before approving

Outcome `review_carefully`. At least one high finding and no blocker. This is not approval.

3 high finding(s), no blockers.

Approval: no. Tests executed: 0. Runtime coverage: not measured.

## Review summary

Blocking findings: 0. Review-required findings: 3. Informational findings: 3. Incomplete checks: 3. Unconfigured checks: 0.

This is not a statement that the checked scope is clear.

Enforcement applied: no. Change guard: configured. Architecture guard: configured.

## Source and baseline identity

Report schema 1 for Tracemark 0.5.0. Index schema 5. Requested baseline `839059fd265115a336a64150907e4fb4d017b9c4`, resolved commit `839059fd265115a336a64150907e4fb4d017b9c4`, source `argument`, trust `pinned`.

HEAD is `839059fd265115a336a64150907e4fb4d017b9c4`. HEAD does not describe the working tree. Source digest `4928108a5495d252` (fnv1a-64, complete). Changed during generation: no. Authenticates an owner: no. Atomic snapshot: no.

Policy `.tracemark/policy.toml` applied from the baseline. Baseline digest 0e5fe36c050d9805. Working-tree digest a4f5e7eff6fa25b3. Working-tree policy differs: yes.

Tree dirty: yes. Index current: yes. The index was stale at the start: yes.

## Changed files and symbols

- `modified src/auth/login.ts`
  - body changed `login` at line 1 [syntax]
- `modified src/checkout/CheckoutService.ts`
  - body changed `placeOrder` at line 3 [syntax]
- `deleted tests/payment.test.ts`

## Change scope verification

policy version 1, mode warn, baseline trust pinned, enforcement not applied, 2 violation(s), 2 in-scope file(s). An in-scope path is not proof the change is correct. A discovered baseline is not independent owner approval

Review required:

- `architecture-introduced` `src/checkout/CheckoutService.ts:1` [static analysis] Introduced violation of checkout-db(Checkout must not import the database). src/checkout/CheckoutService.ts:1:1 imports ../db/DatabaseRepository(value) which resolves to src/db/DatabaseRepository.ts, matching src/db/** . Evidence: static analysis. This is not proof the software is correct or secure.
- `policy-changed` `.tracemark/policy.toml` [static analysis] The policy file was modified relative to the trusted baseline. The working-tree copy cannot authorise this change. The working-tree copy was not applied.
- `protected-path` `src/auth/login.ts` [static analysis] This path matches protected pattern src/auth/** . Allowed paths and exclusions do not override a protected path.

Informational:

- `architecture-incomplete` `src/checkout/CheckoutService.ts:4` [syntax] Incomplete check at src/checkout/CheckoutService.ts:4:57. the dynamic import is not a string literal, so it has no resolved path. Missing imports were not treated as compliant.
- `architecture-unresolved` `src/checkout/CheckoutService.ts:2` [syntax] Unresolved import @app/audit(value) at src/checkout/CheckoutService.ts:2:1. Package names and aliases are not resolved. It was not treated as a verified architectural relationship and it is not a pass.
- `no-test-calls` `src/auth/login.ts:1` [syntax] body changed; no test calls it by name.

## Architecture verification

status violated, 1 introduced, 0 existing, 0 removed, 1 unresolved, 0 not checked, 1 incomplete. A passing rule is not proof the software is correct or secure. No violation does not mean every import was checked

- `violated` `introduced` `checkout-db` `src/checkout/CheckoutService.ts:1:1` [static analysis]
- `unresolved` `unchanged` `src/checkout/CheckoutService.ts:2:1` [syntax]
- `incomplete` `unchanged` `src/checkout/CheckoutService.ts:4:57` [syntax]

## Dependency and impact analysis

- `placeOrder` may affect 1 linked caller(s). Each caller below has its own evidence class. The list is name matching, not a type check.
  - `&lt;file scope&gt;` calls `placeOrder` at `src/checkout/CheckoutService.test.ts:2:24` [inferred]

## Recommended tests

2 test file(s) discovered, 1 recommended, 1 verification gap(s), 0 executed, results not available, runtime coverage not measured. Outcome: recommendations

These are existing tests the evidence connects to the change. They were not executed. A row marked deleted or unavailable is a verification gap and cannot be run. A recommendation is not coverage, a pass, or proof the change is correct.

- linked `src/checkout/CheckoutService.test.ts` (present) The test file imports src/checkout/CheckoutService.ts(value, both). The path candidates for ./CheckoutService include this file.
- linked `tests/payment.test.ts` (deleted) This test file was deleted. It cannot be run. This is not proof the change is covered.

## Verification gaps

Incomplete:

- `architecture` Architecture guard did not finish every file it selected. That is not a pass.
- `test-gaps` At least one recommended test file is deleted or unreadable. It is not a test that can be run.
- `tests` Test recommendations are incomplete or were cut short. A missing recommendation is not proof that no test is needed.

Tests executed: 0. Test results: not available. Runtime coverage: not measured.

## Limitations

- A Rust path call counts only when its path is the indexed owner of that symbol. Vec::new() is not a call to a project function named new . Self::f() counts only from a method.
- A missing finding is not proof of correctness. An unconfigured guard is not a successful guard.
- A path inside the allowed scope is not proof the change is correct.
- Callers are linked by name. Member calls other than this/self, dynamic calls and Rust calls inside macros are not seen, so impact can be larger than shown.
- Change guard reads the policy at the baseline commit. A working-tree edit of .tracemark/policy.toml is not the policy that was applied.
- HEAD is the current commit. It does not describe staged content, uncommitted edits or untracked files.
- JSX such as &lt;Card /&gt; is not read as a call, so a React component used only in JSX shows no callers.
- Review does not itself decide import boundaries. Architecture guard, on the same trusted policy, checks relative JavaScript and TypeScript imports. Package names, aliases, tsconfig paths, Rust and Python imports are not resolved as architectural relationships. An unresolved import is not a pass.
- Structure only: Tracemark did not run, build or test this code. A recommendation is what these rules found, not proof the change is correct.
- Test recommendations name existing JavaScript and TypeScript tests. They were not executed. Tests executed: 0. A recommendation is not coverage or proof the change is correct.
- Tests executed: 0. A recommended test was not run. An executed test would still not, by itself, prove the change is correct. Runtime coverage was not measured.
- The comparison commit is the one this review was given. It is not proof of who committed the policy, and commits already inside it are not part of the comparison.
- The index did not match the tree when this report started. The review rescanned. The result describes that rescan, not the stale index.
- The report does not include file contents or environment variables. Paths, symbol names, import specifiers, test titles, diagnostics and policy text can still contain sensitive strings. Secrets are not scanned.
- The two source reads are not an atomic snapshot. A change that is made and undone between them is not detected.
- This digest is FNV-1a of bytes this process read. It does not authenticate an owner and it is not a signature.
- no-test-calls looks for direct calls by name from test files. A function tested indirectly is still listed.

## Recommended next actions

- At least one high finding and no blocker. This is not approval.
- A person should review the high and medium findings. They are not an unconditional approval.
- Incomplete evidence is not a pass. Read the gaps before treating the report as finished.
- Tests executed: 0. 1 present test file(s) were recommended and 1 verification gap(s) were listed. Run the present tests separately if a person wants that evidence.

