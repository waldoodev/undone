import { formatPrice, roundCents } from "./helpers.js";
import { addTax } from "./tax.js";

export function addItem(cart, item, quantity = 1) {
  const existing = cart.items.find((line) => line.id === item.id);
  if (existing) {
    existing.quantity += quantity;
  } else {
    cart.items.push({ ...item, quantity });
  }
  return cart;
}

export function clearCart(cart) {
  cart.items = [];
  return cart;
}

export function subtotal(cart) {
  return cart.items.reduce((sum, line) => sum + line.price * line.quantity, 0);
}

export function total(cart) {
  const amount = addTax(subtotal(cart), cart.country);
  return roundCents(amount);
}

export function describe(cart) {
  return `${cart.items.length} items, ${formatPrice(total(cart))}`;
}
