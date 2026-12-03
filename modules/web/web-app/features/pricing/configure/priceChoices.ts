import Decimal from 'decimal.js'

import { bestFit, normalizeShape } from '@/features/plans/charges/compile'
import { feeTypeFromPrice } from '@/features/pricing/conversions'
import { buildDefaults } from '@/features/pricing/formData'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

import type { StoredCharge } from '@/features/plans/charges/ChargeForm'
import type { Billing, Cadence, ChargeLock, ChargeShape } from '@/features/plans/charges/compile'
import type { ComponentFeeType } from '@/features/pricing/conversions'
import type { StructuralInfo } from '@/features/pricing/formData'
import type { Price } from '@/rpc/api/prices/v1/models_pb'

// What the "Configure price" panel offers for one line, worked out without React: the prices it
// lists beside the form, the timings a charge of its kind may take, and a discount kept as a price.

/** A catalog price as the charge form keeps it: its values, the charge's metric and seat unit. */
export const chargeOfPrice = (
  price: Price,
  feeType: ComponentFeeType,
  structural: Partial<StructuralInfo> = {}
): StoredCharge => ({
  feeType,
  formData: {
    ...buildDefaults(feeType, price, true),
    ...(structural.metricId !== undefined && { metricId: structural.metricId }),
    ...(structural.slotUnitName !== undefined && { slotUnitName: structural.slotUnitName }),
    ...(structural.quantityId !== undefined && { quantityId: structural.quantityId }),
    ...(structural.billingType !== undefined && { billingType: structural.billingType }),
  },
})

const CADENCE_ORDER: Record<number, number> = {
  [BillingPeriod.MONTHLY]: 0,
  [BillingPeriod.QUARTERLY]: 1,
  [BillingPeriod.SEMIANNUAL]: 2,
  [BillingPeriod.ANNUAL]: 3,
}

/** The product's other prices a line may bill: in its currency, and the rest, shown disabled. */
export interface ProductPriceChoices {
  usable: Price[]
  otherCurrencies: Price[]
}

/**
 * A product's prices beside a line: not archived, not one listed already (`listed`: the line's
 * plan price), billing the line's way (`feeType`, a price of another kind fits another charge),
 * those in `currency` first, shortest cadence first.
 */
export function productPriceChoices(
  prices: Price[],
  currency: string,
  feeType: ComponentFeeType,
  listed: string[] = []
): ProductPriceChoices {
  const shown = prices
    .filter(p => !p.archivedAt && !listed.includes(p.id) && feeTypeFromPrice(p) === feeType)
    .sort(
      (a, b) =>
        a.currency.localeCompare(b.currency) ||
        (CADENCE_ORDER[a.cadence] ?? 9) - (CADENCE_ORDER[b.cadence] ?? 9)
    )
  const same = (p: Price) => p.currency.toUpperCase() === currency.toUpperCase()
  return { usable: shown.filter(same), otherCurrencies: shown.filter(p => !same(p)) }
}

/** The one amount of a price kept as form data (a flat fee, a price per seat); none otherwise. */
export function singleAmount(charge: StoredCharge): string | undefined {
  const data = charge.formData
  const one = (value: unknown) => (value === undefined || value === '' ? undefined : String(value))
  switch (charge.feeType) {
    case 'rate':
      return one(data.rate)
    case 'slot':
      return (data.seatModel ?? 'per_unit') === 'per_unit' ? one(data.unitRate) : undefined
    case 'extraRecurring':
    case 'oneTime':
      return (data.quantityModel ?? 'per_unit') === 'per_unit' && Number(data.quantity ?? 1) === 1
        ? one(data.unitPrice)
        : undefined
    default:
      return undefined
  }
}

/** A percent off as typed: a number above 0 and at most 100. */
export const validPercent = (percent: string | undefined): boolean => {
  const n = Number((percent ?? '').trim())
  return (percent ?? '').trim() !== '' && Number.isFinite(n) && n > 0 && n <= 100
}

/**
 * The charge at `percent` off its one amount, as a subscription keeps a discount (it has no line
 * discount): a custom price, its amount less the percent. None when it has no one amount.
 */
export function discountedCharge(charge: StoredCharge, percent: string): StoredCharge | undefined {
  const amount = singleAmount(charge)
  if (amount === undefined || !validPercent(percent)) return undefined
  let discounted: string
  try {
    discounted = new Decimal(amount)
      .mul(new Decimal(100).minus(percent.trim()))
      .div(100)
      .toDecimalPlaces(8)
      .toString()
  } catch {
    return undefined
  }
  const key =
    charge.feeType === 'rate' ? 'rate' : charge.feeType === 'slot' ? 'unitRate' : 'unitPrice'
  return { ...charge, formData: { ...charge.formData, [key]: discounted } }
}

/** How far `billed` is under `list`, in percent (two decimals); empty when it isn't under it. */
export function percentBelow(list: string | undefined, billed: string | undefined): string {
  const from = Number(list)
  const to = Number(billed)
  if (!from || !Number.isFinite(to) || to >= from) return ''
  return String(Math.round((1 - to / from) * 10000) / 100)
}

// --- Timing: when a charge bills and how often ---

export type Frequency = 'ONCE' | Cadence

export interface TimingChoice<T extends string> {
  value: T
  disabled: boolean
  /** Why it can't be picked, in the panel's words. */
  reason?: string
}

const CADENCES: Cadence[] = ['MONTHLY', 'QUARTERLY', 'SEMIANNUAL', 'ANNUAL']

const KIND_WORDS: Record<ChargeShape['source'], string> = {
  fixed: 'This fee is',
  seats: 'Seats are',
  metered: 'Usage is',
}

/**
 * The timings a charge of this shape may take, its kind fixed by `lock`: every cadence and
 * "once", in advance or in arrears, those it can't take disabled with the reason.
 */
export function timingChoices(
  shape: ChargeShape,
  lock?: ChargeLock
): { frequency: TimingChoice<Frequency>[]; billing: TimingChoice<Billing>[] } {
  const s = normalizeShape(shape)
  const fits = (change: Partial<ChargeShape>) => {
    const next = bestFit(s, change, lock)
    return Boolean(
      next && Object.entries(change).every(([k, v]) => next[k as keyof ChargeShape] === v)
    )
  }
  const levels = s.source === 'metered' && s.model === 'included'
  const once = s.recurrence === 'one_time'

  const onceReason =
    s.source !== 'fixed'
      ? `${levels ? 'Usage levels are' : KIND_WORDS[s.source]} billed every period`
      : 'A one-off fee is another kind of charge, added as a product'
  const frequency: TimingChoice<Frequency>[] = [
    ...(() => {
      const ok =
        s.recurrence === 'one_time' || (s.source === 'fixed' && fits({ recurrence: 'one_time' }))
      return [{ value: 'ONCE' as Frequency, disabled: !ok, reason: ok ? undefined : onceReason }]
    })(),
    ...CADENCES.map(cadence => {
      const ok = !once || fits({ recurrence: 'recurring' })
      return {
        value: cadence as Frequency,
        disabled: !ok,
        reason: ok ? undefined : 'A one-off fee bills once, a recurring one is another charge',
      }
    }),
  ]

  const billingReason = (billing: Billing): string | undefined => {
    if (once) return 'A one-off fee bills when the subscription starts'
    if (s.source === 'metered' && !levels)
      return billing === 'advance' ? 'Usage is billed after it happens' : undefined
    if (s.source === 'seats')
      return billing === 'arrears' ? 'Seats are billed in advance' : undefined
    if (levels) return billing === 'arrears' ? 'Usage levels are billed in advance' : undefined
    if (s.model === 'credit_pack')
      return billing === 'arrears' ? 'Credits are billed in advance' : undefined
    return billing === 'arrears'
      ? 'This kind of charge bills in advance'
      : 'This kind of charge bills in arrears'
  }
  const billing: TimingChoice<Billing>[] = (['advance', 'arrears'] as Billing[]).map(value => {
    const ok = !once && (value === s.billing || fits({ billing: value }))
    return { value, disabled: !ok, reason: ok ? undefined : billingReason(value) }
  })
  return { frequency, billing }
}

/** The frequencies in the panel's words. */
export const FREQUENCY_LABELS: Record<Frequency, string> = {
  ONCE: 'Once',
  MONTHLY: 'Monthly',
  QUARTERLY: 'Quarterly',
  SEMIANNUAL: 'Semiannual',
  ANNUAL: 'Annually',
}

/** What a line is, beside its name in the panel. */
export const lineKindLabel = (feeType: ComponentFeeType): string => {
  switch (feeType) {
    case 'slot':
      return 'Seats'
    case 'usage':
      return 'Usage'
    case 'capacity':
      return 'Usage levels'
    case 'credit':
      return 'Credits'
    case 'oneTime':
      return 'One-time fee'
    default:
      return 'Fixed fee'
  }
}
