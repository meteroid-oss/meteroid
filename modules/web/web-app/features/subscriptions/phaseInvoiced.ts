import type { PhaseFigure } from '@/edition/types'

const PER: Record<number, string> = { 1: 'month', 3: 'quarter', 6: 'half-year', 12: 'year' }

/**
 * What a phase invoices, as the customer pays it: "$12,000 / year + $100 / month". `minimum`, a
 * monthly floor above its charges, reads as that floor a month. None when it can't be priced.
 */
export const phaseInvoicedText = (
  figure: PhaseFigure,
  minimum: number | undefined,
  format: (amount: number) => string
): string | undefined => {
  const monthly = Number(figure.monthly ?? 0)
  if (minimum !== undefined && minimum > monthly + 0.004) return `${format(minimum)} / month`
  if (!figure.invoiced?.length) return figure.monthly ? `${format(monthly)} / month` : undefined
  return figure.invoiced
    .map(({ months, amount }) => `${format(Number(amount))} / ${PER[months] ?? `${months} months`}`)
    .join(' + ')
}
