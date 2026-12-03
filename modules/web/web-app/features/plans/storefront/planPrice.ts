import { termAdverb } from '@/features/plans/currencies/priceCells'
import { PlanOverview, PricedOption } from '@/rpc/api/plans/v1/models_pb'

/** The price in `currency` of `option` (by alias), else of the plan's default there (its first
 * option sold and shown) with a note, as the pricing page picks it. */
export const pricedIn = (
  plan: PlanOverview,
  currency: string | undefined,
  alias: string | undefined
): { priced: PricedOption; note?: string } | undefined => {
  const sold = [...plan.options]
    .filter(o => !o.hidden)
    .sort((a, b) => a.position - b.position)
    .flatMap(option => {
      const priced = plan.pricedOptions.find(
        p => p.currency === currency && p.optionId === option.id
      )
      return priced ? [{ option, priced }] : []
    })
  const named =
    alias !== undefined
      ? sold.find(s => s.option.alias.toLowerCase() === alias.toLowerCase())
      : undefined
  if (named) return { priced: named.priced }
  const [first] = sold
  if (!first) return undefined
  if (alias === undefined) return { priced: first.priced }
  const period = first.priced.period
  const note =
    sold.length > 1
      ? `${first.option.name} only`
      : period !== undefined
        ? `Billed ${termAdverb(period)}`
        : undefined
  return { priced: first.priced, note }
}

/** `$13.1K`, `$0`. */
export const compactMoney = (amount: string, currency: string) => {
  try {
    return new Intl.NumberFormat(undefined, {
      style: 'currency',
      currency,
      currencyDisplay: 'narrowSymbol',
      notation: 'compact',
      maximumFractionDigits: 1,
    }).format(Number(amount))
  } catch {
    return `${amount} ${currency}`
  }
}
