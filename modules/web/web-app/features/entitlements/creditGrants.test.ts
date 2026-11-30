import { type MessageInitShape, create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  CreditGrantAmountSchema,
  CreditGrantLock,
  CreditGrantSchema,
  CreditOveragePriceSchema,
  EntitlementValueSchema,
  FeatureSchema,
} from '@/rpc/api/entitlements/v1/models_pb'
import { CreditPackExpiry_Unit } from '@/rpc/api/prices/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

import {
  CREDITS_OFF_STATUS,
  cadenceLabel,
  creditChange,
  creditChanges,
  creditExpiryLabel,
  creditFieldOf,
  creditGrantOf,
  creditInputOf,
  creditInputs,
  creditLockLabel,
  creditParts,
  creditPeriodLabel,
  creditSection,
  creditsUnusable,
  defaultNewPeriod,
  grantEditedInPricing,
  grantsCredits,
  hasAnyCredits,
  lockEditedInPricing,
  noCreditsGrant,
  notGrantedLabel,
  overageLabel,
  ungrantedFeatures,
} from './creditGrants'

import type { Owner } from './model'

const version: Owner = { case: 'planVersionId', value: 'pv_1' }
const addOn: Owner = { case: 'addOnId', value: 'ao_1' }
const unit = { name: 'Email credit', pluralName: 'Email credits' }

const editable = {
  varies: false,
  paid: false,
  charges: 1,
  editable: true,
  lock: CreditGrantLock.UNSPECIFIED,
}

const amount = (init: MessageInitShape<typeof CreditGrantAmountSchema> = {}) =>
  create(CreditGrantAmountSchema, { ...editable, ...init })

const locked = (lock: CreditGrantLock) => amount({ editable: false, lock })

const grant = (
  init: Omit<
    Exclude<MessageInitShape<typeof CreditGrantSchema>, { $typeName: string }>,
    '$typeName'
  > = {}
) => create(CreditGrantSchema, { featureId: 'emails', owner: { EntityId: version }, ...init })

describe('matching credit grants to rows', () => {
  it('finds the grant of the feature on the listed owner only', () => {
    const grants = [
      grant({ featureId: 'emails', owner: { EntityId: addOn } }),
      grant({ featureId: 'emails', perCycle: { ...editable, amount: '1000' } }),
      grant({ featureId: 'sms' }),
    ]
    expect(creditGrantOf(grants, 'emails', version)?.perCycle?.amount).toBe('1000')
    expect(creditGrantOf(grants, 'emails', addOn)?.owner?.EntityId.value).toBe('ao_1')
    expect(
      creditGrantOf(grants, 'emails', { case: 'planVersionId', value: 'pv_2' })
    ).toBeUndefined()
    expect(creditGrantOf(grants, 'push', version)).toBeUndefined()
  })

  it('reads amounts on plan versions and add-ons only', () => {
    expect(grantsCredits(version)).toBe(true)
    expect(grantsCredits(addOn)).toBe(true)
    expect(grantsCredits({ case: 'subscriptionId', value: 's' })).toBe(false)
    expect(grantsCredits({ case: 'customerId', value: 'c' })).toBe(false)
    expect(grantsCredits({ case: 'planId', value: 'p' })).toBe(false)
  })

  it('reads an owner without credit charges as the server does: only a draft takes credits', () => {
    const draft = noCreditsGrant('emails', version, true)
    expect(draft.perCycle).toMatchObject({ editable: true, lock: CreditGrantLock.UNSPECIFIED })
    expect(draft.perCycle?.amount).toBeUndefined()
    expect(creditSection(draft)).toEqual({
      periods: [],
      addable: ['cycle', 'once'],
      notCreditPack: false,
    })
    const published = noCreditsGrant('emails', version, false)
    expect(published.once).toMatchObject({ editable: false, lock: CreditGrantLock.PUBLISHED })
    expect(creditSection(published)).toEqual({ periods: [], addable: [], notCreditPack: false })
    const addOnGrant = noCreditsGrant('emails', addOn, true)
    expect(addOnGrant.perCycle).toMatchObject({ editable: false, lock: CreditGrantLock.ADD_ON })
    expect(addOnGrant.once).toMatchObject({ editable: false, lock: CreditGrantLock.ADD_ON })
    expect(creditSection(addOnGrant)).toEqual({ periods: [], addable: [], notCreditPack: true })
  })
})

describe('the credits section of the drawer', () => {
  it('defaults a new amount to every billing period on a draft version, none elsewhere', () => {
    const draft = noCreditsGrant('emails', version, true)
    expect(defaultNewPeriod(creditSection(draft), draft)).toBe('cycle')
    const addOnGrant = noCreditsGrant('emails', addOn, true)
    expect(defaultNewPeriod(creditSection(addOnGrant), addOnGrant)).toBeUndefined()
    const published = noCreditsGrant('emails', version, false)
    expect(defaultNewPeriod(creditSection(published), published)).toBeUndefined()
  })

  it("shows a version's period with credits, and offers the other one", () => {
    const g = grant({
      perCycle: { ...editable, amount: '1000' },
      once: { ...editable, charges: 0 },
    })
    const section = creditSection(g)
    expect(section).toEqual({ periods: ['cycle'], addable: ['once'], notCreditPack: false })
    expect(defaultNewPeriod(section, g)).toBe('once')
    expect(creditFieldOf(section, 'cycle')).toBe('creditsCycle')
    expect(creditFieldOf(section, 'once')).toBe('creditsNew')
  })

  it("keeps an add-on credit pack's amount editable in its period, and offers no other", () => {
    const addOnLock = { ...editable, charges: 0, editable: false, lock: CreditGrantLock.ADD_ON }
    const oncePack = grant({
      owner: { EntityId: addOn },
      once: { ...editable, amount: '500', paid: true },
      perCycle: addOnLock,
    })
    expect(creditSection(oncePack)).toEqual({
      periods: ['once'],
      addable: [],
      notCreditPack: false,
    })
    const monthlyPack = grant({
      owner: { EntityId: addOn },
      perCycle: { ...editable, amount: '200', paid: true },
      once: addOnLock,
    })
    expect(creditSection(monthlyPack)).toEqual({
      periods: ['cycle'],
      addable: [],
      notCreditPack: false,
    })
  })

  it('reads an add-on whose charge is no credit pack as no credits, changed in pricing', () => {
    const addOnLock = { ...editable, charges: 0, editable: false, lock: CreditGrantLock.ADD_ON }
    const fee = grant({ owner: { EntityId: addOn }, perCycle: addOnLock, once: addOnLock })
    expect(creditSection(fee)).toEqual({ periods: [], addable: [], notCreditPack: true })
  })

  it('reads the new amount in its period, and each period with credits in its own field', () => {
    const g = grant({
      perCycle: { ...editable, amount: '1000' },
      once: { ...editable, charges: 0 },
    })
    const section = creditSection(g)
    expect(
      creditInputs(section, { creditsCycle: '1200', creditsNew: '50', creditPeriod: 'once' })
    ).toEqual({
      cycle: '1200',
      once: '50',
    })
    // A period that already reads credits never takes the new amount.
    expect(
      creditInputs(section, { creditsCycle: '1000', creditsNew: '50', creditPeriod: 'cycle' })
    ).toEqual({
      cycle: '1000',
    })
  })
})

describe('credit amounts', () => {
  it('name the unit on the first period only', () => {
    const both = grant({
      perCycle: { ...editable, amount: '1000' },
      once: { ...editable, amount: '1000', paid: true },
    })
    expect(creditParts(both, unit)).toEqual([
      { period: 'cycle', label: '1,000 Email credits / period', kind: 'Included credits' },
      { period: 'once', label: '1,000 once', kind: 'Credit pack' },
    ])
    // A free charge granted once is included credits, its period beside it.
    expect(creditParts(grant({ once: { ...editable, amount: '1' } }), unit)).toEqual([
      { period: 'once', label: '1 Email credit once', kind: 'Included credits' },
    ])
  })

  it('read Varies, and nothing for a period without a charge', () => {
    const varying = grant({
      perCycle: { ...editable, varies: true, editable: false, lock: CreditGrantLock.VARIES },
      once: { ...editable, charges: 0 },
    })
    expect(creditParts(varying, unit)).toEqual([
      { period: 'cycle', label: 'Varies / period', kind: 'Included credits' },
    ])
    expect(creditParts(undefined, unit)).toEqual([])
  })

  it('read the cadence and expiry of the charges granting them', () => {
    const monthly = grant({
      perCycle: {
        ...editable,
        amount: '1000',
        cadence: BillingPeriod.MONTHLY,
        expiry: { unit: CreditPackExpiry_Unit.BILLING_PERIOD, value: 0 },
      },
      once: { ...editable, amount: '200', expiry: { unit: CreditPackExpiry_Unit.MONTH, value: 3 } },
    })
    expect(creditParts(monthly, unit)).toEqual([
      {
        period: 'cycle',
        label: '1,000 Email credits / month',
        kind: 'Included credits',
        expiry: 'expire at period end',
      },
      {
        period: 'once',
        label: '200 once',
        kind: 'Included credits',
        expiry: 'expire after 3 months',
      },
    ])
    const yearly = grant({ perCycle: { ...editable, amount: '1', cadence: BillingPeriod.ANNUAL } })
    expect(creditParts(yearly, unit)[0].label).toBe('1 Email credit / year')
    const mixed = grant({
      perCycle: { ...editable, amount: '5', cadenceVaries: true, expiryVaries: true },
    })
    expect(creditParts(mixed, unit)[0]).toMatchObject({
      label: '5 Email credits / period',
      expiry: 'expiry varies',
    })
  })

  it('name the period by its cadence', () => {
    expect(creditPeriodLabel('cycle', amount({ cadence: BillingPeriod.QUARTERLY }))).toBe(
      'Every quarter'
    )
    expect(creditPeriodLabel('cycle', amount({ cadence: BillingPeriod.SEMIANNUAL }))).toBe(
      'Every 6 months'
    )
    expect(
      creditPeriodLabel('cycle', amount({ cadence: BillingPeriod.MONTHLY, cadenceVaries: true }))
    ).toBe('Every billing period')
    expect(creditPeriodLabel('cycle', undefined)).toBe('Every billing period')
    expect(creditPeriodLabel('once', amount())).toBe('Once')
    expect(cadenceLabel(BillingPeriod.ANNUAL)).toBe('Every year')
    expect(cadenceLabel(undefined)).toBe('Every billing period')
    expect(
      creditExpiryLabel(amount({ expiry: { unit: CreditPackExpiry_Unit.DAY, value: 1 } }))
    ).toBe('expire after 1 day')
    expect(creditExpiryLabel(amount())).toBeUndefined()
  })

  it('feed the input as a plain number', () => {
    expect(creditInputOf(amount({ amount: '1000.000' }))).toBe('1000')
    expect(creditInputOf(amount({ amount: '12.50' }))).toBe('12.5')
    expect(creditInputOf(undefined)).toBe('')
  })
})

describe('locks', () => {
  it('read as a short status, none when editable', () => {
    expect(creditLockLabel(amount())).toBeUndefined()
    expect(creditLockLabel(locked(CreditGrantLock.PUBLISHED))).toBe('Published')
    expect(creditLockLabel(locked(CreditGrantLock.SEVERAL_CHARGES))).toBe('Several charges')
    expect(creditLockLabel(locked(CreditGrantLock.VARIES))).toBe('Varies')
    // An add-on's lock reads as its action, "Add a credit pack in pricing", not as a status.
    expect(creditLockLabel(locked(CreditGrantLock.ADD_ON))).toBe('Edited in pricing')
  })

  it('point to pricing when pricing lifts them', () => {
    expect(lockEditedInPricing(locked(CreditGrantLock.SEVERAL_CHARGES))).toBe(true)
    expect(lockEditedInPricing(locked(CreditGrantLock.VARIES))).toBe(true)
    expect(lockEditedInPricing(locked(CreditGrantLock.PUBLISHED))).toBe(false)
    expect(lockEditedInPricing(locked(CreditGrantLock.ADD_ON))).toBe(false)
    expect(grantEditedInPricing(grant({ once: locked(CreditGrantLock.VARIES) }))).toBe(true)
    expect(grantEditedInPricing(grant({ once: locked(CreditGrantLock.PUBLISHED) }))).toBe(false)
    expect(grantEditedInPricing(undefined)).toBe(false)
  })
})

describe('saving an amount', () => {
  const current = amount({ amount: '1000' })

  it('writes a changed whole number, nothing when unchanged', () => {
    expect(creditChange('cycle', current, '1,500')).toEqual({
      change: { period: 'cycle', amount: '1500' },
    })
    expect(creditChange('cycle', current, '1000')).toEqual({})
    expect(creditChange('cycle', current, ' 1 000 ')).toEqual({})
  })

  it('removes the credits when emptied, nothing when there were none', () => {
    expect(creditChange('once', current, '')).toEqual({ change: { period: 'once' } })
    expect(creditChange('once', amount(), '')).toEqual({})
  })

  it('takes whole numbers only for a unit of precision 0', () => {
    for (const input of ['1.5', '0', 'abc', '-3', '1e3'])
      expect(creditChange('cycle', current, input, 0).error).toBe('Enter a whole number above 0')
    expect(creditChange('cycle', current, '1.0', 0)).toEqual({
      change: { period: 'cycle', amount: '1' },
    })
  })

  it("takes decimals up to the unit's precision", () => {
    expect(creditChange('cycle', current, '1,250.75', 2)).toEqual({
      change: { period: 'cycle', amount: '1250.75' },
    })
    expect(creditChange('cycle', current, '12.50', 2)).toEqual({
      change: { period: 'cycle', amount: '12.5' },
    })
    expect(creditChange('cycle', current, '12.505', 2).error).toBe(
      'Enter a number above 0 with at most 2 decimals'
    )
    expect(creditChange('cycle', current, '0.00', 2).error).toBe(
      'Enter a number above 0 with at most 2 decimals'
    )
  })

  it('checks at most 6 decimals while the unit is not known', () => {
    expect(creditChange('cycle', current, '0.000001')).toEqual({
      change: { period: 'cycle', amount: '0.000001' },
    })
    expect(creditChange('cycle', current, '0.0000001').error).toBe(
      'Enter a number above 0 with at most 6 decimals'
    )
  })

  it('writes nothing for an untouched fractional amount, whatever the precision', () => {
    const fractional = amount({ amount: '12.505' })
    expect(creditChange('cycle', fractional, creditInputOf(fractional), 2)).toEqual({})
    expect(creditChange('cycle', fractional, '12.5050', 0)).toEqual({})
  })

  it('never writes a locked period', () => {
    expect(creditChange('cycle', locked(CreditGrantLock.PUBLISHED), '5')).toEqual({})
  })

  it('reads every period, stopping at the first invalid one', () => {
    const g = grant({
      perCycle: { ...editable, amount: '1000' },
      once: { ...editable, amount: '50' },
    })
    expect(creditChanges(g, { cycle: '1000', once: '' }, 0)).toEqual({
      changes: [{ period: 'once' }],
    })
    expect(creditChanges(g, { cycle: '1500', once: '75' }, 0)).toEqual({
      changes: [
        { period: 'cycle', amount: '1500' },
        { period: 'once', amount: '75' },
      ],
    })
    expect(creditChanges(g, { cycle: '1.5', once: '75' }, 0).error).toEqual({
      period: 'cycle',
      message: 'Enter a whole number above 0',
    })
  })
})

describe('credits of a feature that is off', () => {
  const row = (enabled: boolean) => ({
    featureId: 'emails',
    value: create(EntitlementValueSchema, { value: { case: 'booleanValue', value: { enabled } } }),
  })
  const on = row(true)
  const off = row(false)
  const withCredits = grant({ perCycle: { ...editable, amount: '1000' } })

  it('are unusable when every row of the feature on the owner is off', () => {
    expect(creditsUnusable(withCredits, [off])).toBe(true)
    expect(creditsUnusable(withCredits, [off, { ...on, featureId: 'sms' }])).toBe(true)
    expect(creditsUnusable(withCredits, [off, on])).toBe(false)
    expect(creditsUnusable(withCredits, [on])).toBe(false)
  })

  it('read nothing without credits or rows', () => {
    expect(creditsUnusable(grant({ perCycle: { ...editable, charges: 0 } }), [off])).toBe(false)
    expect(creditsUnusable(withCredits, [])).toBe(false)
    expect(creditsUnusable(undefined, [off])).toBe(false)
    expect(hasAnyCredits(withCredits)).toBe(true)
    expect(CREDITS_OFF_STATUS).toBe('Off: credits not usable')
  })
})

describe('credit charges no feature lets the customer use', () => {
  const feature = (id: string, name: string) => create(FeatureSchema, { id, name })
  const value = (enabled: boolean) =>
    create(EntitlementValueSchema, { value: { case: 'booleanValue', value: { enabled } } })
  const listing = (rows: { featureId: string; enabled: boolean; resourceId?: string }[]) => ({
    creditGrants: [
      grant({ featureId: 'emails', creditUnitId: 'cu_e' }),
      grant({ featureId: 'sms', creditUnitId: 'cu_e' }),
      grant({ featureId: 'tokens', creditUnitId: 'cu_t' }),
    ],
    entitlements: rows.map(r => ({
      featureId: r.featureId,
      value: value(r.enabled),
      resourceId: r.resourceId,
    })),
    features: [feature('emails', 'Emails'), feature('sms', 'SMS'), feature('tokens', 'Tokens')],
  })

  it('names the limits counted from the unit without an on row', () => {
    expect(ungrantedFeatures(listing([]), 'cu_e').map(f => f.name)).toEqual(['Emails', 'SMS'])
    expect(
      ungrantedFeatures(listing([{ featureId: 'emails', enabled: true }]), 'cu_e').map(f => f.name)
    ).toEqual(['SMS'])
    expect(notGrantedLabel(ungrantedFeatures(listing([]), 'cu_e'))).toBe(
      'Not granted to Emails, SMS'
    )
  })

  it('counts an off row, or a row on one resource, as not granted', () => {
    const rows = [
      { featureId: 'emails', enabled: false },
      { featureId: 'sms', enabled: true, resourceId: 'res_1' },
    ]
    expect(ungrantedFeatures(listing(rows), 'cu_e').map(f => f.name)).toEqual(['Emails', 'SMS'])
  })

  it('reads nothing for credit in money or an unknown listing', () => {
    expect(ungrantedFeatures(listing([]), undefined)).toEqual([])
    expect(ungrantedFeatures(undefined, 'cu_e')).toEqual([])
    expect(notGrantedLabel([])).toBeUndefined()
  })
})

describe('overage price', () => {
  const price = (currency: string, p?: string, varies = false) =>
    create(CreditOveragePriceSchema, { currency, price: p, varies })

  it('reads per credit in each currency', () => {
    expect(overageLabel([price('EUR', '0.01')])).toBe('Overage €0.01 / credit')
    expect(overageLabel([price('EUR', '0.01'), price('USD', '0.0125')])).toBe(
      'Overage €0.01 / credit · $0.0125 / credit'
    )
  })

  it('reads Varies, and says when no price applies', () => {
    expect(overageLabel([price('EUR', undefined, true)])).toBe('Overage varies')
    expect(overageLabel([price('EUR', '0.01'), price('USD', undefined, true)])).toBe(
      'Overage €0.01 / credit · varies (USD)'
    )
    expect(overageLabel([price('EUR')])).toBe('No overage price')
    expect(overageLabel([])).toBeUndefined()
  })
})
