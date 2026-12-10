import { discountFor } from "./DiscountCalculator";
import { saveOrder } from "../db/DatabaseRepository";
import { audit } from "@app/audit";

export function placeOrder(amount: number): number {
  const total = amount - discountFor(amount);
  saveOrder(total);
  audit(total);
  return total;
}

export async function loadPlugin(name: string): Promise<unknown> {
  return import(name);
}
