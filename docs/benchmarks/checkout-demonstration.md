# Checkout demonstration

This is the output of one run of the fixture in `examples/test-intelligence`. The `before` tree was committed, then `src/checkout/CheckoutService.ts` was replaced with the assignment in `changed/`. Nothing in that tree was executed. The commit id below belongs to that temporary fixture, not to this repository.

`tracemark tests` discovered 6 test files and recommended 3. `CheckoutService.test.ts` is linked, with a direct import, a name match for `placeOrder`, and a filename key. `tests/payment.test.ts` is linked by import even though its name does not mention checkout. `flow.test.ts` is inferred through `flow.ts`. `CheckoutServiceHelper.test.ts` was rejected. `DiscountCalculator.test.ts` and `DatabaseRepository.test.ts` were discovered and not recommended. `@app/audit` stays unresolved, and the index copy (line 2) is not collapsed with the working-tree copy (line 3). `import(name)` is `dynamic-unknown`. `complete` is false. Tests executed: 0.

Change guard reported 0 path violations. The file is in scope. That is not proof the change is correct. Architecture guard reported one introduced violation: checkout now imports `DatabaseRepository`. The review recommendation is "Review carefully before approving" because of that high finding. The test rows did not change that recommendation.

## `tracemark tests`

```
Tests compared the working tree with HEAD (6b27ada).
6 test file(s) discovered, 3 recommended, 0 verification gap(s), 0 executed, results not available, runtime coverage not measured. Outcome: recommendations.
These are existing tests the evidence connects to the change. They were not executed. A recommendation is not coverage, a pass, or proof the change is correct.

linked src/checkout/CheckoutService.test.ts  (file)  present
  linked  direct-import  current  src/checkout/CheckoutService.ts  [static analysis]  both
  chain: src/checkout/CheckoutService.test.ts -> src/checkout/CheckoutService.ts
  symbols: placeOrder (text differs)
  The test file imports `src/checkout/CheckoutService.ts` (value, both). The path candidates for `./CheckoutService` include this file.
  This is a file-path convention, not the TypeScript compiler. It is not proof the test runs the change, passes, or asserts the right thing.
  inferred  name-call  not-applicable  src/checkout/CheckoutService.ts  [inferred]  both
  chain: src/checkout/CheckoutService.test.ts -> src/checkout/CheckoutService.ts
  symbols: placeOrder (text differs)
  This test file calls `placeOrder`, and `src/checkout/CheckoutService.ts` declares placeOrder. This is a name match, not a verified call.
  A shared name is not a verified call. The receiver was not checked, and the test was not run.
  heuristic  filename  not-applicable  src/checkout/CheckoutService.ts  [inferred]  both
  chain: src/checkout/CheckoutService.test.ts -> src/checkout/CheckoutService.ts
  symbols: placeOrder (text differs)
  The file name matches `src/checkout/CheckoutService.ts` by the convention key `checkout/CheckoutService`. This is a filename heuristic, not an import and not a compiler-verified relationship.
  A matching file name is not an import and not proof this test runs the changed file.

linked tests/payment.test.ts  (file)  present
  linked  direct-import  current  src/checkout/CheckoutService.ts  [static analysis]  both
  chain: tests/payment.test.ts -> src/checkout/CheckoutService.ts
  symbols: placeOrder (text differs)
  The test file imports `src/checkout/CheckoutService.ts` (value, both). The path candidates for `../src/checkout/CheckoutService` include this file.
  This is a file-path convention, not the TypeScript compiler. It is not proof the test runs the change, passes, or asserts the right thing.
  inferred  name-call  not-applicable  src/checkout/CheckoutService.ts  [inferred]  both
  chain: tests/payment.test.ts -> src/checkout/CheckoutService.ts
  symbols: placeOrder (text differs)
  This test file calls `placeOrder`, and `src/checkout/CheckoutService.ts` declares placeOrder. This is a name match, not a verified call.
  A shared name is not a verified call. The receiver was not checked, and the test was not run.

inferred src/checkout/flow.test.ts  (file)  present
  inferred  indirect-import  current  src/checkout/CheckoutService.ts  [static analysis]  both
  chain: src/checkout/flow.test.ts -> src/checkout/flow.ts -> src/checkout/CheckoutService.ts
  symbols: placeOrder (text differs)
  A resolved import chain of 2 hops reaches `src/checkout/CheckoutService.ts` (value, both).
  An indirect path-convention chain is not proof the test runs the change. Traversal stops at the documented depth.

Not recommended:
  heuristic  src/checkout/CheckoutServiceHelper.test.ts  The name is similar to `src/checkout/CheckoutService.ts`, but the convention key `checkout/CheckoutServiceHelper` is not `checkout/CheckoutService`. No resolved import connects them. This is not a recommendation.

Tests executed: 0. Test results: not available. Runtime coverage: not measured.
```

The machine-readable result of `tracemark tests --json` for this same tree is `checkout-demonstration.json`. Its header is:

```
tests_discovered: 6
cases_discovered: 6
tests_recommended: 3
tests_gaps: 0
tests_executed: 0
test_results: not available
runtime_coverage: not measured
outcome: recommendations
complete: false
truncated: false
depth: 3
```

## `tracemark guard`

```
Change guard compared the working tree with HEAD (6b27ada).
Baseline trust: supplied. Enforcement applied: no.
policy version 1, mode warn, baseline trust supplied, enforcement not applied, 0 violation(s), 1 in-scope file(s). An in-scope path is not proof the change is correct. A discovered baseline is not independent owner approval.

modified src/checkout/CheckoutService.ts  [in-scope]
  Matches allowed pattern `src/checkout/**`. This is not proof the change is correct.

Architecture guard: status violated, 1 introduced, 0 existing, 0 removed, 1 unresolved, 0 not checked, 1 incomplete. A passing rule is not proof the software is correct or secure. No violation does not mean every import was checked.
  violated checkout-db  src/checkout/CheckoutService.ts:2:1  ../db/DatabaseRepository  [static analysis]
    Introduced violation of `checkout-db` (Checkout must not import the database). src/checkout/CheckoutService.ts:2:1 imports `../db/DatabaseRepository` (value) which resolves to `src/db/DatabaseRepository.ts`, matching `src/db/**`. Evidence: static analysis. This is not proof the software is correct or secure. Evidence copy: working tree.
  unresolved   src/checkout/CheckoutService.ts:2:1  @app/audit  [syntax]
    Unresolved import `@app/audit` (value) at src/checkout/CheckoutService.ts:2:1. Package names and aliases are not resolved. It was not treated as a verified architectural relationship and it is not a pass.
  incomplete   src/checkout/CheckoutService.ts:10:10    [syntax]
    Incomplete check at src/checkout/CheckoutService.ts:10:10. the dynamic import is not a string literal, so it has no resolved path. Missing imports were not treated as compliant.
```

## `tracemark review`

```
Recommendation: Review carefully before approving
1 high finding(s), no blockers.
Compared with HEAD (6b27ada). 1 file(s) changed. Index rescanned first.
Change guard: policy version 1, mode warn, baseline trust supplied, enforcement not applied, 0 violation(s), 1 in-scope file(s). An in-scope path is not proof the change is correct. A discovered baseline is not independent owner approval.
Architecture guard: status violated, 1 introduced, 0 existing, 0 removed, 1 unresolved, 0 not checked, 1 incomplete. A passing rule is not proof the software is correct or secure. No violation does not mean every import was checked.
Tests: 6 test file(s) discovered, 3 recommended, 0 verification gap(s), 0 executed, results not available, runtime coverage not measured. Outcome: recommendations.
These are existing tests the evidence connects to the change. They were not executed. A recommendation is not coverage, a pass, or proof the change is correct.
  linked src/checkout/CheckoutService.test.ts  The test file imports `src/checkout/CheckoutService.ts` (value, both). The path candidates for `./CheckoutService` include this file.
  linked tests/payment.test.ts  The test file imports `src/checkout/CheckoutService.ts` (value, both). The path candidates for `../src/checkout/CheckoutService` include this file.
  inferred src/checkout/flow.test.ts  A resolved import chain of 2 hops reaches `src/checkout/CheckoutService.ts` (value, both).
  not recommended: src/checkout/CheckoutServiceHelper.test.ts  The name is similar to `src/checkout/CheckoutService.ts`, but the convention key `checkout/CheckoutServiceHelper` is not `checkout/CheckoutService`. No resolved import connects them. This is not a recommendation.

HIGH     architecture-introduced  src/checkout/CheckoutService.ts:2  checkout-db  [static analysis]
  Introduced violation of `checkout-db` (Checkout must not import the database). src/checkout/CheckoutService.ts:2:1 imports `../db/DatabaseRepository` (value) which resolves to `src/db/DatabaseRepository.ts`, matching `src/db/**`. Evidence: static analysis. This is not proof the software is correct or secure. Evidence copy: working tree.

INFO     architecture-unresolved  src/checkout/CheckoutService.ts:2    [syntax]
  Unresolved import `@app/audit` (value) at src/checkout/CheckoutService.ts:2:1. Package names and aliases are not resolved. It was not treated as a verified architectural relationship and it is not a pass.

INFO     architecture-incomplete  src/checkout/CheckoutService.ts:10    [syntax]
  Incomplete check at src/checkout/CheckoutService.ts:10:10. the dynamic import is not a string literal, so it has no resolved path. Missing imports were not treated as compliant.
```

The desktop window was not opened. The review screen reads `review.tests` from this same report. Compilation of the desktop app is a separate check.
