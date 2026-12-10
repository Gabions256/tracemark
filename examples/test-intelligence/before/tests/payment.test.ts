import { placeOrder } from "../src/checkout/CheckoutService";

test("bills the cart", () => {
  placeOrder(5);
});
