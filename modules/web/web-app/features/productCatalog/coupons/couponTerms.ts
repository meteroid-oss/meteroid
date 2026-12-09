import { format } from 'date-fns'

import { eligibilitySummary, isOpen } from '@/features/eligibility/eligibility'
import { parseUtc } from '@/lib/utils/date'
import { ChargeKind, CouponDiscount_CreditScope } from '@/rpc/api/coupons/v1/models_pb'

import type { Rule } from '@/features/eligibility/eligibility'
import type {
  CouponCharges,
  CouponChargesSchema,
  CouponDiscountSchema,
  CouponDiscount_CurrencyAmount,
} from '@/rpc/api/coupons/v1/models_pb'
import type { MessageInitShape } from '@bufbuild/protobuf'

export interface AmountRow {
  currency: string
  amount: string
}

/** The same discount or credit in currencies other than `currency`. */
const amountsOf = (currency: string, others: AmountRow[] = []) =>
  others
    .map(r => ({ currency: r.currency, amount: r.amount.trim() }))
    .filter(r => r.currency && r.currency !== currency)

/** The fixed discount: the main amount, and the same discount in other currencies. */
export const fixedDiscountOf = (amount: string, currency: string, others: AmountRow[] = []) => ({
  amount,
  currency,
  amounts: amountsOf(currency, others),
})

export type DiscountFormValues =
  | { discountType: 'percentage'; percentage?: string }
  | { discountType: 'fixed'; amount?: string; currency: string; otherAmounts?: AmountRow[] }
  | {
      discountType: 'credit'
      creditAmount: string
      currency: string
      creditExpiresInDays?: number
      creditSubscriptionOnly?: boolean
      otherAmounts?: AmountRow[]
    }

/** The discount a coupon's form gives, as the create and edit requests send it. */
export const couponDiscountOf = (
  form: DiscountFormValues
): MessageInitShape<typeof CouponDiscountSchema> => {
  switch (form.discountType) {
    case 'fixed':
      return {
        discountType: {
          case: 'fixed',
          value: fixedDiscountOf(form.amount ?? '', form.currency, form.otherAmounts),
        },
      }
    case 'credit':
      return {
        discountType: {
          case: 'credit',
          value: {
            amount: form.creditAmount,
            currency: form.currency,
            amounts: amountsOf(form.currency, form.otherAmounts),
            expiresInDays: form.creditExpiresInDays,
            scope: form.creditSubscriptionOnly
              ? CouponDiscount_CreditScope.SUBSCRIPTION
              : CouponDiscount_CreditScope.CUSTOMER,
          },
        },
      }
    case 'percentage':
      return { discountType: { case: 'percentage', value: { percentage: form.percentage } } }
  }
}

/** The charges a discount takes off: every one, some kinds ("fixed fees only"), some products. */
export type ChargeScope = 'all' | 'kinds' | 'products'
export type ChargeKindKey = 'fixed' | 'seats' | 'usage' | 'credit'

export interface ChargesFormValues {
  chargeScope?: ChargeScope
  chargeKinds?: string[]
  chargeProductIds?: string[]
}

/** The kinds a coupon may be limited to, as the plan editor names charges. */
export const CHARGE_KINDS: { key: ChargeKindKey; kind: ChargeKind; label: string }[] = [
  { key: 'fixed', kind: ChargeKind.FIXED, label: 'Fixed fees' },
  { key: 'seats', kind: ChargeKind.SEATS, label: 'Seats' },
  { key: 'usage', kind: ChargeKind.USAGE, label: 'Usage' },
  { key: 'credit', kind: ChargeKind.CREDIT, label: 'Credit packs' },
]

/** The charges as the create and edit requests send them; no scope: every charge. */
export const couponChargesOf = (
  form: ChargesFormValues
): MessageInitShape<typeof CouponChargesSchema> => {
  if (form.chargeScope === 'kinds' && form.chargeKinds?.length) {
    const kinds = CHARGE_KINDS.filter(k => form.chargeKinds?.includes(k.key)).map(k => k.kind)
    return { scope: { case: 'kinds', value: { kinds } } }
  }
  if (form.chargeScope === 'products' && form.chargeProductIds?.length) {
    return { scope: { case: 'products', value: { productIds: form.chargeProductIds } } }
  }
  return {}
}

/** A coupon's charges as its form holds them. */
export const chargesFormOf = (charges: CouponCharges | undefined): Required<ChargesFormValues> => {
  const scope = charges?.scope
  if (scope?.case === 'kinds') {
    return {
      chargeScope: 'kinds',
      chargeKinds: CHARGE_KINDS.filter(k => scope.value.kinds.includes(k.kind)).map(k => k.key),
      chargeProductIds: [],
    }
  }
  if (scope?.case === 'products') {
    return { chargeScope: 'products', chargeKinds: [], chargeProductIds: scope.value.productIds }
  }
  return { chargeScope: 'all', chargeKinds: [], chargeProductIds: [] }
}

/** "Fixed fees only", "Seats and usage only", "2 products only"; empty: every charge. */
export const chargesSummary = (form: ChargesFormValues): string => {
  if (form.chargeScope === 'kinds' && form.chargeKinds?.length) {
    const labels = CHARGE_KINDS.filter(k => form.chargeKinds?.includes(k.key)).map((k, i) =>
      i === 0 ? k.label : k.label.toLowerCase()
    )
    const listed =
      labels.length === 1
        ? labels[0]
        : `${labels.slice(0, -1).join(', ')} and ${labels[labels.length - 1]}`
    return `${listed} only`
  }
  if (form.chargeScope === 'products' && form.chargeProductIds?.length) {
    const n = form.chargeProductIds.length
    return `${n} ${n === 1 ? 'product' : 'products'} only`
  }
  return ''
}

/** A fixed discount's or credit's amounts in currencies other than its main one. */
export const otherAmountsOf = (fixed: {
  currency: string
  amounts: CouponDiscount_CurrencyAmount[]
}): AmountRow[] =>
  fixed.amounts
    .filter(a => a.currency !== fixed.currency)
    .map(a => ({ currency: a.currency, amount: a.amount }))

/** A picked day (the picker's local midnight) as that day in UTC, which coupon dates are. */
export const couponDate = (date: Date | undefined) =>
  date ? format(date, "yyyy-MM-dd'T'HH:mm:ss'Z'") : undefined

/** A coupon's UTC date as the same day and time on the viewer's calendar, `couponDate`'s inverse. */
export const parseCouponDate = (value: string | undefined) => {
  if (!value) return undefined
  const utc = parseUtc(value)
  return new Date(
    utc.getUTCFullYear(),
    utc.getUTCMonth(),
    utc.getUTCDate(),
    utc.getUTCHours(),
    utc.getUTCMinutes(),
    utc.getUTCSeconds()
  )
}

export interface CouponTerms {
  validFrom?: Date
  expiresAt?: Date
  redemptionLimit?: number
  reusable?: boolean
  otherAmounts?: AmountRow[]
  creditExpiresInDays?: number
  creditSubscriptionOnly?: boolean
  addOnCount?: number
  charges?: ChargesFormValues
  eligibility?: Rule
}

/** Whether a condition is set, so the disclosure opens on it. */
export const hasCouponTerms = (terms: CouponTerms) => couponTermsSummary(terms) !== ''

/** What the conditions set, in one line: "From 1 Dec · EUR 10 · Brazil only"; empty: none. */
export const couponTermsSummary = (
  terms: CouponTerms,
  country: (code: string) => string = code => code
): string => {
  const parts: string[] = []
  if (terms.validFrom) parts.push(`From ${format(terms.validFrom, 'd MMM')}`)
  if (terms.expiresAt) parts.push(`Until ${format(terms.expiresAt, 'd MMM')}`)
  // A cleared number input holds '', hence the truthiness checks.
  if (terms.redemptionLimit) {
    const limit = terms.redemptionLimit
    parts.push(`Max ${limit} ${limit === 1 ? 'redemption' : 'redemptions'}`)
  }
  if (terms.reusable) parts.push('Reusable')
  for (const row of terms.otherAmounts ?? []) {
    if (row.currency && row.amount.trim()) parts.push(`${row.currency} ${row.amount.trim()}`)
  }
  if (terms.creditExpiresInDays) {
    const days = terms.creditExpiresInDays
    parts.push(`Credit expires after ${days} ${days === 1 ? 'day' : 'days'}`)
  }
  if (terms.creditSubscriptionOnly) parts.push('One subscription only')
  if (terms.addOnCount) {
    parts.push(terms.addOnCount === 1 ? '1 add-on' : `${terms.addOnCount} add-ons`)
  }
  const charges = terms.charges && chargesSummary(terms.charges)
  if (charges) parts.push(charges)
  const rule = terms.eligibility
  if (rule && !isOpen(rule)) {
    parts.push(
      rule.countries.length && !rule.properties.length
        ? `${eligibilitySummary(rule, country).replace(/^Only customers in /, '')} only`
        : eligibilitySummary(rule, country)
    )
  }
  return parts.join(' · ')
}
