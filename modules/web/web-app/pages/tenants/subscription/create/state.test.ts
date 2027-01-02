import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { PriceComponentSchema } from '@/rpc/api/pricecomponents/v1/models_pb'
import { PriceSchema } from '@/rpc/api/prices/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'

import {
  billsNothing,
  chargesNothing,
  createSubscriptionAtom,
  effectiveSubscriptionPrices,
  resourceFor,
  soldPrices,
  withCustomerToday,
  withStart,
} from './state'

const pack = (id: string, cadence: BillingPeriod, unitPrice: string) =>
  create(PriceSchema, {
    id,
    cadence,
    currency: 'EUR',
    pricing: { case: 'creditPricing', value: { unitPrice, quantity: 1, creditAmount: '10' } },
  })

const component = create(PriceComponentSchema, {
  id: 'pc_1',
  prices: [pack('monthly', BillingPeriod.MONTHLY, '0'), pack('annual', BillingPeriod.ANNUAL, '90')],
})

const none = { removed: [], parameterized: [], overridden: [], extra: [] }

describe('effectiveSubscriptionPrices', () => {
  it('takes only the price the server resolves for a component', () => {
    const inOneOption = { ...component, prices: [component.prices[0]] }
    expect(effectiveSubscriptionPrices([inOneOption], none, [], 'EUR').map(p => p.id)).toEqual([
      'monthly',
    ])
  })

  it('counts nothing for a component whose price is still ambiguous', () => {
    expect(effectiveSubscriptionPrices([component], none, [], 'EUR')).toEqual([])
  })
})

describe('resourceFor', () => {
  it('keeps the URL resource for the URL customer only', () => {
    expect(resourceFor('cus_a', {}, 'cus_a', 'res_1')).toBe('res_1')
    expect(resourceFor('cus_b', {}, 'cus_a', 'res_1')).toBeUndefined()
    expect(
      resourceFor('cus_b', { customerId: 'cus_a', resourceId: 'res_1' }, 'cus_a', 'res_1')
    ).toBeUndefined()
    expect(
      resourceFor('cus_a', { customerId: 'cus_a', resourceId: 'res_2' }, 'cus_a', 'res_1')
    ).toBe('res_2')
  })
})

const rate = (id: string, value: string) =>
  create(PriceSchema, {
    id,
    cadence: BillingPeriod.MONTHLY,
    currency: 'EUR',
    pricing: { case: 'ratePricing', value: { rate: value } },
  })
const usage = create(PriceSchema, {
  id: 'usage',
  currency: 'EUR',
  pricing: { case: 'usagePricing', value: { model: { case: 'perUnit', value: '0' } } },
})
const plan = (...prices: ReturnType<typeof rate>[]) =>
  prices.map((p, i) => create(PriceComponentSchema, { id: `pc_${i}`, prices: [p] }))

describe('a sale that charges nothing', () => {
  it('reads a standard plan with every price at zero as free', () => {
    const prices = soldPrices(plan(rate('base', '0')), none, [], 'EUR')
    expect(chargesNothing(prices)).toBe(true)
    expect(billsNothing(prices)).toBe(true)
  })

  it('charges once a price is positive, usage is billed or a price is unknown', () => {
    expect(
      chargesNothing(soldPrices(plan(rate('base', '0'), rate('pro', '9')), none, [], 'EUR'))
    ).toBe(false)
    expect(chargesNothing(soldPrices(plan(usage), none, [], 'EUR'))).toBe(false)
    expect(chargesNothing(soldPrices(plan(rate('base', '0')), none, [{}], 'EUR'))).toBe(false)
  })

  it('reads the editor: a removed charge is not sold, an added add-on is', () => {
    const components = plan(rate('base', '0'), rate('pro', '9'))
    expect(chargesNothing(soldPrices(components, { ...none, removed: ['pc_1'] }, [], 'EUR'))).toBe(
      true
    )
    expect(
      chargesNothing(
        soldPrices(plan(rate('base', '0')), none, [{ price: rate('addon', '5') }], 'EUR')
      )
    ).toBe(false)
  })

  it('still writes an invoice for included credit', () => {
    const prices = soldPrices([{ ...component, prices: [component.prices[0]] }], none, [], 'EUR')
    expect(chargesNothing(prices)).toBe(true)
    expect(billsNothing(prices)).toBe(false)
  })
})

describe('withStart', () => {
  const untilDec22 = {
    ...createSubscriptionAtom.init,
    startDate: new Date(2026, 11, 1),
    startsToday: false,
    trialMode: 'custom' as const,
    trialUntil: new Date(2026, 11, 22),
  }

  it('keeps the length seen, in days, once it starts at checkout or when activated', () => {
    const later = [ActivationCondition.ON_CHECKOUT, ActivationCondition.MANUAL]
    for (const activationCondition of later) {
      const next = withStart(untilDec22, { activationCondition }, '2026-11-28')
      expect(next).toEqual(
        expect.objectContaining({ activationCondition, trialDuration: 21, trialUntil: undefined })
      )
    }
  })

  it('keeps an end date while it starts on a date', () => {
    const startDate = new Date(2026, 11, 5)
    const next = withStart(
      untilDec22,
      { startDate, activationCondition: ActivationCondition.ON_START },
      '2026-11-28'
    )
    expect(next).toEqual(
      expect.objectContaining({ startDate, trialUntil: untilDec22.trialUntil, startsToday: false })
    )
  })

  it('leaves a trial in days as it is', () => {
    const inDays = { ...untilDec22, trialUntil: undefined, trialDuration: 7 }
    expect(
      withStart(inDays, { activationCondition: ActivationCondition.ON_CHECKOUT }, '2026-11-28')
    ).toEqual(expect.objectContaining({ trialDuration: 7, trialUntil: undefined }))
  })
})

describe('a start today', () => {
  const startsToday = { ...createSubscriptionAtom.init, startDate: new Date(2026, 11, 26) }

  it("is the customer's today, wherever the viewer is", () => {
    const next = withCustomerToday(startsToday, '2026-12-27')
    expect(next.startDate).toEqual(new Date(2026, 11, 27))
    expect(next.startsToday).toBe(true)
  })

  it('leaves a picked date as picked', () => {
    const picked = { ...startsToday, startsToday: false }
    expect(withCustomerToday(picked, '2026-12-27')).toBe(picked)
  })

  it("starts today when the date picked is the customer's today", () => {
    const pick = (day: number) =>
      withStart(
        startsToday,
        { startDate: new Date(2026, 11, day), activationCondition: ActivationCondition.ON_START },
        '2026-12-27'
      ).startsToday
    expect(pick(27)).toBe(true)
    expect(pick(26)).toBe(false)
  })
})
