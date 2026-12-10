# Test intelligence fixture

This is a small TypeScript tree used to demonstrate test recommendations. It is not an application. Nothing here is installed, and the tests are not executed.

`before/` is the trusted baseline, including `.tracemark/policy.toml`. `changed/src/checkout/CheckoutService.ts` is the assignment that changes checkout. The check should recommend existing tests, show why, and report that zero tests were executed.
