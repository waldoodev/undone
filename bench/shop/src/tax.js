const RATES = { US: 0.07, PL: 0.23, DE: 0.19 };

export function taxRate(country) {
  return RATES[country] ?? 0;
}

export function addTax(amount, country) {
  return amount * (1 + taxRate(country));
}
