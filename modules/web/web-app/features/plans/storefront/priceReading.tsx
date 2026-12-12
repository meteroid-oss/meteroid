import { ReactNode } from 'react'

import { termPer } from '@/features/plans/currencies/priceCells'
import { formatAmount, priceDisplay } from '@/features/plans/pricingpage/cardPrice'
import { pricedIn } from '@/features/plans/storefront/planPrice'
import { PlanOverview } from '@/rpc/api/plans/v1/models_pb'
import { PricingCard } from '@/rpc/api/pricingpage/v1/pricingpage_pb'

export type Reading = { headline: ReactNode; extras: string[] }

export const muted = (text: string) => <span className="text-muted-foreground">{text}</span>

/**
 * A plan's price as its pricing page card reads it, in the page's currency and option: the lead
 * figure, then what comes on top ("3 seats included", "+ $0.002 / call", "+ LLM tokens"). Off the
 * page (a draft, a plan not offered), the plans list's headline and "+ usage".
 */
export const readPrice = (
  plan: PlanOverview,
  card: PricingCard | undefined,
  currency: string | undefined,
  option: string | undefined
): Reading => {
  if (card && currency) {
    const shown = priceDisplay(card, currency)
    if (shown.kind === 'free') return { headline: 'Free', extras: [] }
    if (shown.kind === 'custom') return { headline: muted('Custom'), extras: [] }
    if (shown.kind === 'written')
      return {
        headline: (
          <>
            {shown.amount}
            {shown.detail && muted(` ${shown.detail}`)}
          </>
        ),
        extras: shown.lines,
      }
    if (shown.kind === 'priced')
      return {
        headline: (
          <>
            {shown.from && muted('from ')}
            {shown.amount}
            {shown.per && muted(` ${shown.per}`)}
          </>
        ),
        extras: [...(shown.included ? [shown.included] : []), ...shown.extras.map(l => l.text)],
      }
  }
  if (plan.salesLed && plan.hidePrice) return { headline: muted('Custom'), extras: [] }
  const priced = currency ? pricedIn(plan, currency, option)?.priced : undefined
  if (!currency || !priced)
    return {
      headline: (
        <span className="text-warning">{currency ? `No ${currency} price` : 'No price'}</span>
      ),
      extras: [],
    }
  const usage = priced.hasUsage ? ['+ usage'] : []
  if (priced.amount === undefined) return { headline: muted('Usage'), extras: [] }
  const free = Number(priced.amount) === 0 && !priced.hasUsage && !priced.unit
  const per = [
    priced.unit && `/ ${priced.unit}`,
    priced.period !== undefined && `/ ${termPer(priced.period)}`,
  ]
    .filter(Boolean)
    .join(' ')
  return {
    headline: free ? (
      'Free'
    ) : (
      <>
        {priced.fromLowest && muted('from ')}
        {formatAmount(priced.amount, currency)}
        {per && muted(` ${per}`)}
      </>
    ),
    extras: usage,
  }
}
