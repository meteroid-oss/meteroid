import { create } from '@bufbuild/protobuf'

import { termAdverb } from '@/features/plans/currencies/priceCells'
import {
  PlanOverview,
  PlanType,
  PricedOption,
  PricedOptionSchema,
} from '@/rpc/api/plans/v1/models_pb'

/** It bills nothing (ADR-0028): no currency, sold in every one. `free` is set on listed plans. */
export const billsNothing = (plan: Pick<PlanOverview, 'free' | 'planType'>) =>
  plan.free || plan.planType === PlanType.FREE

/** Its price per option in `currency`; a plan that bills nothing is free in every currency
 * (ADR-0028). */
export const pricesIn = (plan: PlanOverview, currency: string): PricedOption[] => {
  const free = () =>
    plan.options.map(option =>
      create(PricedOptionSchema, { currency, optionId: option.id, amount: '0' })
    )
  if (plan.unpriced || plan.planType === PlanType.FREE) return free()
  const priced = plan.pricedOptions.filter(p => p.currency === currency)
  return priced.length === 0 && billsNothing(plan) ? free() : priced
}

/** Whether a customer paying in `currency` can buy the plan. */
export const sellsIn = (plan: PlanOverview, currency: string) => pricesIn(plan, currency).length > 0

/** The currencies of `tenantCurrencies` and others the plan is sold in. */
export const soldCurrencies = (plan: PlanOverview, tenantCurrencies: string[]) => [
  ...new Set([
    ...plan.pricedOptions.map(priced => priced.currency),
    ...tenantCurrencies.filter(code => sellsIn(plan, code)),
  ]),
]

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
      const priced = currency
        ? pricesIn(plan, currency).find(p => p.optionId === option.id)
        : undefined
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
