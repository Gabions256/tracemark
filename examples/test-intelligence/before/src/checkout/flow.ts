import { placeOrder } from "./CheckoutService";

export function runCheckout(amount: number): number {
  return placeOrder(amount);
}
