import { discountFor } from "./DiscountCalculator";
import { audit } from "@app/audit";

export function placeOrder(amount: number): number {
  audit(amount);
  return amount - discountFor(amount);
}

export async function loadPlugin(name: string): Promise<unknown> {
  return import(name);
}
