import { hasTerm, optionCell } from '@/features/plans/currencies/priceCells'
import { FeeStructure_BillingType } from '@/rpc/api/prices/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import { SubscriptionFeeBillingPeriod } from '@/rpc/api/subscriptions/v1/models_pb'
import { formatDateOnly } from '@/utils/date'
import { formatCurrencyNoRounding, formatUsage } from '@/utils/numbers'

import type { PlanOption } from '@/rpc/api/plans/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { PhasePromotion } from '@/rpc/api/subscriptionphases/v1/subscriptionphases_pb'
import type { SubscriptionFee } from '@/rpc/api/subscriptions/v1/models_pb'

const CADENCE: Record<SubscriptionFeeBillingPeriod, string> = {
  [SubscriptionFeeBillingPeriod.ONE_TIME]: 'one-time',
  [SubscriptionFeeBillingPeriod.MONTHLY]: 'monthly',
  [SubscriptionFeeBillingPeriod.QUARTERLY]: 'quarterly',
  [SubscriptionFeeBillingPeriod.SEMIANNUAL]: 'every 6 months',
  [SubscriptionFeeBillingPeriod.YEARLY]: 'annually',
}

export const cadenceWord = (period: SubscriptionFeeBillingPeriod) => CADENCE[period] ?? 'monthly'

export const sentence = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

const inAdvance = (period: SubscriptionFeeBillingPeriod) =>
  period === SubscriptionFeeBillingPeriod.YEARLY
    ? 'annually, upfront'
    : `${cadenceWord(period)}, in advance`

/**
 * How a line bills, in the words of the deal: "per seat, monthly", "monthly, in advance",
 * "annually, upfront", "one-time", "usage, billed monthly".
 */
export const lineBillingWords = (line: {
  period: SubscriptionFeeBillingPeriod
  fee?: Pick<SubscriptionFee, 'fee'>
}): string => {
  const { period } = line
  const fee = line.fee?.fee
  if (period === SubscriptionFeeBillingPeriod.ONE_TIME) return 'one-time'
  switch (fee?.case) {
    case 'oneTime':
      return 'one-time'
    case 'slot':
      return `per ${fee.value.unit || 'seat'}, ${cadenceWord(period)}`
    case 'usage':
      return `usage, billed ${cadenceWord(period)}`
    case 'recurring':
      return fee.value.billingType === FeeStructure_BillingType.ARREAR
        ? `${cadenceWord(period)}, in arrears`
        : inAdvance(period)
    case 'credit':
      return fee.value.once ? 'one-time, at the start' : inAdvance(period)
    default:
      return inAdvance(period)
  }
}

/** A capacity fee's allowance: "includes 1,000 units, then €0.10 per unit". */
export const capacityWords = (
  fee: { included: bigint | number; overageRate: string },
  currency: string
): string => {
  const included = `includes ${formatUsage(Number(fee.included))} units`
  return Number(fee.overageRate) > 0
    ? `${included}, then ${formatCurrencyNoRounding(fee.overageRate, currency)} per unit`
    : included
}

/** An example of usage the quote states for information: it is not billed as such. */
export const illustrativeUsage = (quantity: number, amount: string, currency: string) =>
  `Illustrative usage: ${quantity.toLocaleString()} units = ${formatCurrencyNoRounding(amount, currency)}`

const OPTION_CADENCE: Record<BillingPeriod, string> = {
  [BillingPeriod.MONTHLY]: 'Monthly',
  [BillingPeriod.QUARTERLY]: 'Quarterly',
  [BillingPeriod.SEMIANNUAL]: 'Every 6 months',
  [BillingPeriod.ANNUAL]: 'Annually',
}

/**
 * The cadence of each option when the plan's options differ by cadence only (each bills every
 * recurring price on one cadence, its own); undefined otherwise.
 */
export const optionCadences = (
  options: PlanOption[],
  components: PriceComponent[],
  currency: string
): Map<string, string> | undefined => {
  if (options.length < 2) return undefined
  const cadences = new Map<string, string>()
  for (const option of options) {
    const terms = new Set(
      components.flatMap(c =>
        optionCell(c, option.id, currency)
          .filter(hasTerm)
          .map(p => p.cadence)
      )
    )
    if (terms.size !== 1) return undefined
    const [cadence] = terms
    cadences.set(option.id, OPTION_CADENCE[cadence] ?? '')
  }
  const distinct = new Set(cadences.values())
  return distinct.size === options.length ? cadences : undefined
}

/** "First invoice, Mar 1, 2027", or without its day when the server could not date it. */
export const firstInvoiceLabel = (on?: string) =>
  on ? `First invoice, ${formatDateOnly(on)}` : 'First invoice'

/** What the recurring totals leave out: line discounts are in, the deal's discounts are not. */
export const RECURRING_NOTE =
  'Recurring amounts are at the starting prices, before coupons, intro discounts and tax.'

const forMonths = (months?: number) =>
  months ? ` for ${months} month${months === 1 ? '' : 's'}` : ''

/**
 * A phase's promotion as the customer reads it: "20% off for 3 months", "€100.00 credit",
 * "SSO for 3 months". A feature is named by `featureName` when known.
 */
export const promotionWords = (
  promotion: Pick<PhasePromotion, 'definition' | 'months'>,
  featureName?: (featureId: string) => string | undefined
): string | undefined => {
  const def = promotion.definition
  switch (def.case) {
    case 'discount': {
      const inner = def.value.discount
      const off =
        inner.case === 'percentage'
          ? `${Number(inner.value)}% off`
          : inner.case === 'fixed'
            ? `${formatCurrencyNoRounding(inner.value.amount, inner.value.currency)} off`
            : undefined
      if (!off) return undefined
      const scope = def.value.addOnIds.length > 0 ? ' add-ons' : ''
      return `${off}${scope}${forMonths(promotion.months)}`
    }
    case 'credit':
      return `${formatCurrencyNoRounding(def.value.amount, def.value.currency)} credit`
    case 'entitlement':
      return `${featureName?.(def.value.featureId) ?? 'Additional features'}${forMonths(promotion.months)}`
    default:
      return undefined
  }
}
