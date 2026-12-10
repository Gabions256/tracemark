import { placeOrder } from "./CheckoutService";

describe("checkout", () => {
  it("places an order", () => {
    placeOrder(50);
  });
});
