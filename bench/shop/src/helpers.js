export function formatPrice(amount) {
  return `$${amount.toFixed(2)}`;
}

export function roundCents(amount) {
  return Math.round(amount * 100) / 100;
}

export const clamp = (value, low, high) => Math.min(high, Math.max(low, value));
