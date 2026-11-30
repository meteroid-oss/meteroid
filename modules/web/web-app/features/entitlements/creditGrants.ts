import { create } from '@bufbuild/protobuf'
import Decimal from 'decimal.js'

import { creditChargeLabel } from '@/features/pricing/creditCharge'
import { formatCurrencyNoRounding } from '@/lib/utils/numbers'
import {
  type CreditGrant,
  type CreditGrantAmount,
  CreditGrantLock,
  CreditGrantPeriod,
  CreditGrantSchema,
  type CreditOveragePrice,
  type Entitlement,
  type Feature,
} from '@/rpc/api/entitlements/v1/models_pb'
import { CreditPackExpiry_Unit } from '@/rpc/api/prices/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

import { type Owner, creditAmountLabel, isOffValue } from './model'
import { formatDecimalGrouped } from './utils'

type CreditUnitNames = { name: string; pluralName: string }

export type CreditPeriodKey = 'cycle' | 'once'

export const CREDIT_PERIODS: CreditPeriodKey[] = ['cycle', 'once']

export const CREDIT_PERIOD: Record<CreditPeriodKey, CreditGrantPeriod> = {
  cycle: CreditGrantPeriod.CYCLE,
  once: CreditGrantPeriod.ONCE,
}

export const CREDIT_PERIOD_LABEL: Record<CreditPeriodKey, string> = {
  cycle: 'Every billing period',
  once: 'Once',
}

// The cadences the pricing editor bills a charge on, as a credit charge grants on them.
export const CREDIT_CADENCES = [
  BillingPeriod.MONTHLY,
  BillingPeriod.QUARTERLY,
  BillingPeriod.SEMIANNUAL,
  BillingPeriod.ANNUAL,
] as const

const CADENCE_PER: Record<BillingPeriod, string> = {
  [BillingPeriod.MONTHLY]: 'month',
  [BillingPeriod.QUARTERLY]: 'quarter',
  [BillingPeriod.SEMIANNUAL]: '6 months',
  [BillingPeriod.ANNUAL]: 'year',
}

/** "Every month"; "Every billing period" without a cadence (a new charge takes each option's). */
export const cadenceLabel = (cadence: BillingPeriod | undefined) =>
  cadence === undefined ? CREDIT_PERIOD_LABEL.cycle : `Every ${CADENCE_PER[cadence]}`

/** The one cadence the period's charges grant on; unset once, without a charge, or when they differ. */
const cadenceOf = (a: CreditGrantAmount | undefined) => (a?.cadenceVaries ? undefined : a?.cadence)

/** The field label of a period: "Every month", "Every billing period", "Once". */
export const creditPeriodLabel = (period: CreditPeriodKey, a: CreditGrantAmount | undefined) =>
  period === 'once' ? CREDIT_PERIOD_LABEL.once : cadenceLabel(cadenceOf(a))

/** "expire at period end", "expire after 3 months"; unset when they never expire. */
export function creditExpiryLabel(a: CreditGrantAmount | undefined): string | undefined {
  if (a?.expiryVaries) return 'expiry varies'
  const expiry = a?.expiry
  if (!expiry) return undefined
  if (expiry.unit === CreditPackExpiry_Unit.BILLING_PERIOD) return 'expire at period end'
  const unit =
    expiry.unit === CreditPackExpiry_Unit.DAY
      ? 'day'
      : expiry.unit === CreditPackExpiry_Unit.MONTH
        ? 'month'
        : undefined
  if (!unit || expiry.value <= 0) return undefined
  return `expire after ${expiry.value} ${unit}${expiry.value === 1 ? '' : 's'}`
}

/** Plan versions and add-ons grant credits through their credit charges; other owners only switch the limit on or off. */
export const grantsCredits = (owner: Owner | undefined) =>
  owner?.case === 'planVersionId' || owner?.case === 'addOnId'

const sameOwner = (grant: CreditGrant, owner: Owner) => {
  const id = grant.owner?.EntityId
  return id?.case === owner.case && id.value === owner.value
}

export const grantOwner = (grant: CreditGrant | undefined): Owner | undefined => {
  const id = grant?.owner?.EntityId
  return id && id.case !== undefined ? id : undefined
}

export const creditGrantOf = (
  grants: readonly CreditGrant[],
  featureId: string,
  owner: Owner
): CreditGrant | undefined => grants.find(g => g.featureId === featureId && sameOwner(g, owner))

const amountOf = (editable: boolean, lock: CreditGrantLock) => ({
  varies: false,
  paid: false,
  charges: 0,
  editable,
  lock: editable ? CreditGrantLock.UNSPECIFIED : lock,
})

/**
 * The grant of an owner whose charges grant none of the unit, as the server reads it: a draft
 * version takes credits from the grant; a published one and an add-on that is no credit pack of
 * the unit do not (its one charge is changed in pricing).
 */
export function noCreditsGrant(
  featureId: string,
  owner: Owner,
  isDraftVersion: boolean
): CreditGrant {
  const draft = owner.case === 'planVersionId' && isDraftVersion
  const locked = owner.case === 'addOnId' ? CreditGrantLock.ADD_ON : CreditGrantLock.PUBLISHED
  const none = amountOf(draft, locked)
  return create(CreditGrantSchema, {
    featureId,
    owner: { EntityId: owner },
    perCycle: none,
    once: none,
  })
}

export const periodAmount = (grant: CreditGrant | undefined, period: CreditPeriodKey) =>
  period === 'cycle' ? grant?.perCycle : grant?.once

/** The period reads credits: an amount, or one that varies. */
export const hasCredits = (a: CreditGrantAmount | undefined): a is CreditGrantAmount =>
  !!a && (a.amount !== undefined || a.varies)

/** "Included credits" or "Credit pack", as pricing names the charge; its period reads beside it. */
export const creditKindLabel = (a: Pick<CreditGrantAmount, 'paid'>) =>
  creditChargeLabel(a.paid, false)

export const hasAnyCredits = (grant: CreditGrant | undefined) =>
  CREDIT_PERIODS.some(period => hasCredits(periodAmount(grant, period)))

/** The grant's credits are kept but refused: every row of the feature on the owner is off. */
export const CREDITS_OFF_STATUS = 'Off: credits not usable'

export const creditsUnusable = (
  grant: CreditGrant | undefined,
  rows: readonly Pick<Entitlement, 'featureId' | 'value'>[]
) => {
  const own = rows.filter(row => row.featureId === grant?.featureId)
  return (
    hasAnyCredits(grant) && own.length > 0 && own.every(row => !!row.value && isOffValue(row.value))
  )
}

export type CreditPart = { period: CreditPeriodKey; label: string; kind: string; expiry?: string }

/** "1,000 Email credits / month", then "1,000 once": the unit is named on the first part only. */
export function creditParts(
  grant: CreditGrant | undefined,
  unit: CreditUnitNames | undefined
): CreditPart[] {
  const parts: CreditPart[] = []
  for (const period of CREDIT_PERIODS) {
    const a = periodAmount(grant, period)
    if (!hasCredits(a)) continue
    const cadence = cadenceOf(a)
    const suffix =
      period === 'once' ? ' once' : ` / ${cadence === undefined ? 'period' : CADENCE_PER[cadence]}`
    const value = a.varies
      ? 'Varies'
      : parts.length === 0
        ? creditAmountLabel(a.amount ?? '0', unit)
        : formatDecimalGrouped(a.amount ?? '0')
    const expiry = creditExpiryLabel(a)
    const part: CreditPart = { period, label: `${value}${suffix}`, kind: creditKindLabel(a) }
    parts.push(expiry ? { ...part, expiry } : part)
  }
  return parts
}

// An add-on's lock reads as its action instead ("Add a credit pack in pricing").
const LOCK_LABEL: Partial<Record<CreditGrantLock, string>> = {
  [CreditGrantLock.PUBLISHED]: 'Published',
  [CreditGrantLock.SEVERAL_CHARGES]: 'Several charges',
  [CreditGrantLock.VARIES]: 'Varies',
}

/** Why the period's credits are not edited from the grant; unset when they are. */
export const creditLockLabel = (a: CreditGrantAmount | undefined): string | undefined =>
  !a || a.editable ? undefined : (LOCK_LABEL[a.lock] ?? 'Edited in pricing')

/** These locks are lifted in the owner's pricing, which the grant links to. */
export const lockEditedInPricing = (a: CreditGrantAmount | undefined) =>
  !!a &&
  !a.editable &&
  (a.lock === CreditGrantLock.SEVERAL_CHARGES || a.lock === CreditGrantLock.VARIES)

export const grantEditedInPricing = (grant: CreditGrant | undefined) =>
  CREDIT_PERIODS.some(period => lockEditedInPricing(periodAmount(grant, period)))

/**
 * The drawer's credits: a field per period reading credits, the periods a new amount may take, and
 * whether the owner is an add-on whose one charge is no credit pack of the unit.
 */
export type CreditSection = {
  periods: CreditPeriodKey[]
  addable: CreditPeriodKey[]
  notCreditPack: boolean
}

/** An add-on is one charge: it grants the period its credit pack grants, and gains no other. */
export function creditSection(grant: CreditGrant): CreditSection {
  const periods = CREDIT_PERIODS.filter(period => hasCredits(periodAmount(grant, period)))
  const addOn = grantOwner(grant)?.case === 'addOnId'
  const addable =
    addOn && periods.length > 0
      ? []
      : CREDIT_PERIODS.filter(period => {
          const a = periodAmount(grant, period)
          return !!a?.editable && !hasCredits(a)
        })
  const notCreditPack =
    addOn &&
    periods.length === 0 &&
    addable.length === 0 &&
    CREDIT_PERIODS.some(period => periodAmount(grant, period)?.lock === CreditGrantLock.ADD_ON)
  return { periods, addable, notCreditPack }
}

/** A plan version grants every billing period by default, an add-on once. */
export function defaultNewPeriod(
  section: CreditSection,
  grant: CreditGrant
): CreditPeriodKey | undefined {
  const preferred: CreditPeriodKey = grantOwner(grant)?.case === 'addOnId' ? 'once' : 'cycle'
  return section.addable.includes(preferred) ? preferred : section.addable[0]
}

/** "1000" for the amount input; empty without one. */
export const creditInputOf = (a: CreditGrantAmount | undefined) => {
  if (a?.amount === undefined) return ''
  try {
    return new Decimal(a.amount).toFixed()
  } catch {
    return a.amount
  }
}

export const CREDIT_FIELD = { cycle: 'creditsCycle', once: 'creditsOnce' } as const
export const CREDIT_NEW_FIELD = 'creditsNew'

export type CreditFields = {
  creditsCycle?: string
  creditsOnce?: string
  creditsNew?: string
  creditPeriod?: CreditPeriodKey
}

/** The form field of a period: its own when it reads credits, else the new amount's. */
export const creditFieldOf = (section: CreditSection, period: CreditPeriodKey) =>
  section.periods.includes(period) ? CREDIT_FIELD[period] : CREDIT_NEW_FIELD

/** What the form says of each period. */
export function creditInputs(
  section: CreditSection,
  d: CreditFields
): Partial<Record<CreditPeriodKey, string>> {
  const inputs: Partial<Record<CreditPeriodKey, string>> = {}
  for (const period of section.periods) inputs[period] = d[CREDIT_FIELD[period]]
  if (d.creditPeriod && section.addable.includes(d.creditPeriod))
    inputs[d.creditPeriod] = d.creditsNew
  return inputs
}

export type CreditChange = { period: CreditPeriodKey; amount?: string }

// Credit units take 0 to 6 decimals; the server checks the unit's own when it is not known here.
const MAX_CREDIT_PRECISION = 6

const amountMessage = (precision: number) =>
  precision === 0
    ? 'Enter a whole number above 0'
    : `Enter a number above 0 with at most ${precision} decimals`

/**
 * What saving `input` writes: an amount, a removal (no amount), or nothing; an error for an invalid
 * input. Commas and spaces group thousands; an unchanged amount writes nothing, whatever its decimals.
 */
export function creditChange(
  period: CreditPeriodKey,
  current: CreditGrantAmount | undefined,
  input: string | undefined,
  precision?: number
): { change?: CreditChange; error?: string } {
  if (!current?.editable) return {}
  const text = (input ?? '').trim().replace(/[,\s]/g, '')
  if (!text) return current.amount === undefined ? {} : { change: { period } }
  const places = precision ?? MAX_CREDIT_PRECISION
  if (!/^\d+(\.\d+)?$/.test(text)) return { error: amountMessage(places) }
  const amount = new Decimal(text)
  if (current.amount !== undefined && amount.eq(current.amount)) return {}
  if (amount.isZero() || amount.decimalPlaces() > places) return { error: amountMessage(places) }
  return { change: { period, amount: amount.toFixed() } }
}

/** Every period's write, or the first invalid input's error. */
export function creditChanges(
  grant: CreditGrant,
  inputs: Partial<Record<CreditPeriodKey, string>>,
  precision?: number
): { changes: CreditChange[]; error?: { period: CreditPeriodKey; message: string } } {
  const changes: CreditChange[] = []
  for (const period of CREDIT_PERIODS) {
    const { change, error } = creditChange(
      period,
      periodAmount(grant, period),
      inputs[period],
      precision
    )
    if (error) return { changes, error: { period, message: error } }
    if (change) changes.push(change)
  }
  return { changes }
}

/**
 * The live limits counted from `creditUnitId` whose credits the owner's charges grant, with no
 * `on` row there: the charge grants credits that no feature on the owner lets the customer use.
 */
export function ungrantedFeatures(
  listing:
    | {
        creditGrants: readonly CreditGrant[]
        entitlements: readonly Pick<Entitlement, 'featureId' | 'value' | 'resourceId'>[]
        features: readonly Feature[]
      }
    | undefined,
  creditUnitId: string | undefined
): Feature[] {
  if (!listing || !creditUnitId) return []
  const rows = listing.entitlements.filter(row => !row.resourceId)
  return listing.creditGrants
    .filter(g => g.creditUnitId === creditUnitId)
    .filter(
      g => !rows.some(row => row.featureId === g.featureId && !!row.value && !isOffValue(row.value))
    )
    .flatMap(g => listing.features.filter(f => f.id === g.featureId))
}

/** "Not granted to Emails, SMS". */
export const notGrantedLabel = (features: readonly Pick<Feature, 'name'>[]) =>
  features.length ? `Not granted to ${features.map(f => f.name).join(', ')}` : undefined

const overagePart = (p: CreditOveragePrice, single: boolean) => {
  if (p.varies) return single ? 'varies' : `varies (${p.currency})`
  if (p.price === undefined) return single ? undefined : `none (${p.currency})`
  return `${formatCurrencyNoRounding(p.price, p.currency)} / credit`
}

/** "Overage €0.01 / credit", "Overage varies", "No overage price"; one part per currency. */
export function overageLabel(prices: readonly CreditOveragePrice[]): string | undefined {
  if (prices.length === 0) return undefined
  const single = prices.length === 1
  const parts = prices.map(p => overagePart(p, single)).filter(Boolean)
  return parts.length ? `Overage ${parts.join(' · ')}` : 'No overage price'
}
