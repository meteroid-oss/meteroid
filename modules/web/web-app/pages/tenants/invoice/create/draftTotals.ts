import Decimal from 'decimal.js'

/** A line of the new invoice, as the form holds it: major units, its tax rate in percent. */
export interface DraftLine {
  quantity: number
  unitPrice: number
  taxRate?: number
}

export interface DraftTotals {
  subtotal: Decimal
  /** The discount taken off, at most the subtotal. */
  discount: Decimal
  /** The tax by rate (percent), rates above 0 only, lowest first. */
  taxes: { rate: number; amount: Decimal }[]
  tax: Decimal
  /** What the customer pays: net plus tax, or the tax-included figure less the discount. */
  total: Decimal
}

/** A line's amount before discount and tax: quantity × unit price. */
export const lineAmount = (line: Pick<DraftLine, 'quantity' | 'unitPrice'>) =>
  new Decimal(line.quantity || 0).mul(line.unitPrice || 0)

/**
 * The new invoice's figures as the summary estimates them before the server's preview: the
 * discount spread over the lines in proportion to their amounts, each line taxed at its rate,
 * on top of its price or carved out of it when prices include tax. Unrounded: the summary rounds
 * when it formats, and the invoice itself is computed by the server.
 */
export const draftTotals = (
  lines: DraftLine[],
  discount = 0,
  taxInclusive = false
): DraftTotals => {
  const subtotal = lines.reduce((sum, line) => sum.add(lineAmount(line)), new Decimal(0))
  const taken = Decimal.min(Decimal.max(new Decimal(discount || 0), 0), subtotal)
  const kept = subtotal.isZero() ? new Decimal(0) : subtotal.sub(taken).div(subtotal)

  const byRate = new Map<number, Decimal>()
  for (const line of lines) {
    const rate = line.taxRate || 0
    if (rate <= 0) continue
    const base = lineAmount(line).mul(kept)
    const tax = taxInclusive ? base.mul(rate).div(100 + rate) : base.mul(rate).div(100)
    byRate.set(rate, (byRate.get(rate) ?? new Decimal(0)).add(tax))
  }
  const taxes = [...byRate.entries()]
    .sort(([a], [b]) => a - b)
    .map(([rate, amount]) => ({ rate, amount }))
  const tax = taxes.reduce((sum, t) => sum.add(t.amount), new Decimal(0))
  const net = subtotal.sub(taken)

  return {
    subtotal,
    discount: taken,
    taxes,
    tax,
    total: taxInclusive ? net : net.add(tax),
  }
}
