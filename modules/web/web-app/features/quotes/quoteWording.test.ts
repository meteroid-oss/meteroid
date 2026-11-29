import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { optionLabel, startLabel } from '@/features/quotes/editor/quoteLabels'
import {
  capacityWords,
  firstInvoiceLabel,
  illustrativeUsage,
  lineBillingWords,
  optionCadences,
  promotionWords,
  sentence,
} from '@/features/quotes/quoteWording'
import { PlanOptionSchema } from '@/rpc/api/plans/v1/models_pb'
import { PriceComponentSchema } from '@/rpc/api/pricecomponents/v1/models_pb'
import { FeeStructure_BillingType } from '@/rpc/api/prices/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import { PhasePromotionSchema } from '@/rpc/api/subscriptionphases/v1/subscriptionphases_pb'
import {
  SubscriptionFeeBillingPeriod as Period,
  SubscriptionFeeSchema,
} from '@/rpc/api/subscriptions/v1/models_pb'

import type { MessageInitShape } from '@bufbuild/protobuf'

type Fee = NonNullable<MessageInitShape<typeof SubscriptionFeeSchema>['fee']>
const fee = (value: Fee) => create(SubscriptionFeeSchema, { fee: value })

describe('a line in deal words', () => {
  it('says how each kind of fee bills', () => {
    const words = (period: Period, value: Fee) => lineBillingWords({ period, fee: fee(value) })
    expect(words(Period.MONTHLY, { case: 'rate', value: { rate: '100' } })).toBe(
      'monthly, in advance'
    )
    expect(words(Period.YEARLY, { case: 'rate', value: { rate: '1200' } })).toBe(
      'annually, upfront'
    )
    expect(words(Period.MONTHLY, { case: 'slot', value: { unit: 'seat', unitRate: '10' } })).toBe(
      'per seat, monthly'
    )
    expect(words(Period.MONTHLY, { case: 'usage', value: {} })).toBe('usage, billed monthly')
    expect(words(Period.ONE_TIME, { case: 'oneTime', value: { rate: '500' } })).toBe('one-time')
    expect(
      words(Period.QUARTERLY, {
        case: 'recurring',
        value: { rate: '9', billingType: FeeStructure_BillingType.ARREAR },
      })
    ).toBe('quarterly, in arrears')
    expect(words(Period.MONTHLY, { case: 'credit', value: { once: true } })).toBe(
      'one-time, at the start'
    )
  })

  it("states a capacity's allowance and its overage", () => {
    expect(capacityWords({ included: 1000n, overageRate: '0.1' }, 'EUR')).toBe(
      'includes 1,000 units, then €0.10 per unit'
    )
    expect(capacityWords({ included: 500n, overageRate: '0' }, 'EUR')).toBe('includes 500 units')
    expect(sentence('per seat, monthly')).toBe('Per seat, monthly')
  })

  it('labels a usage example as illustrative', () => {
    expect(illustrativeUsage(10000, '250', 'EUR')).toBe(
      'Illustrative usage: 10,000 units = €250.00'
    )
  })

  it('dates the first invoice when the server does', () => {
    expect(firstInvoiceLabel('2027-03-01')).toBe('First invoice, Mar 1, 2027')
    expect(firstInvoiceLabel(undefined)).toBe('First invoice')
  })
})

describe('the editor labels', () => {
  it('says when a quote without a start date starts', () => {
    expect(startLabel()).toBe('When signed')
    expect(startLabel('Mar 1, 2027')).toBe('Mar 1, 2027')
  })

  it('names the option picker by cadence only when the options are cadences', () => {
    const monthly = create(PlanOptionSchema, { id: 'm', name: 'Monthly', position: 0 })
    const annual = create(PlanOptionSchema, { id: 'a', name: 'Annual', position: 1 })
    const price = (id: string, cadence: BillingPeriod) => ({
      id,
      currency: 'EUR',
      cadence,
      pricing: { case: 'ratePricing' as const, value: { rate: '10' } },
    })
    const component = (cadences: [BillingPeriod, BillingPeriod]) =>
      create(PriceComponentSchema, {
        id: 'fee',
        prices: [price('pm', cadences[0]), price('pa', cadences[1])],
        optionPrices: [
          { optionId: 'm', priceId: 'pm' },
          { optionId: 'a', priceId: 'pa' },
        ],
      })

    const byCadence = optionCadences(
      [monthly, annual],
      [component([BillingPeriod.MONTHLY, BillingPeriod.ANNUAL])],
      'EUR'
    )
    expect(byCadence && Object.fromEntries(byCadence)).toEqual({ m: 'Monthly', a: 'Annually' })
    expect(
      optionCadences(
        [monthly, annual],
        [component([BillingPeriod.MONTHLY, BillingPeriod.MONTHLY])],
        'EUR'
      )
    ).toBeUndefined()
    expect(optionLabel(true)).toBe('Billing cadence')
    expect(optionLabel(false)).toBe('Option')
  })
})

describe("a phase's promotions in deal words", () => {
  type Init = MessageInitShape<typeof PhasePromotionSchema>
  const words = (init: Init, name?: (id: string) => string | undefined) =>
    promotionWords(create(PhasePromotionSchema, init), name)

  it('states a discount, with its months', () => {
    const percent = { case: 'percentage' as const, value: '20' }
    expect(
      words({ definition: { case: 'discount', value: { discount: percent } }, months: 3 })
    ).toBe('20% off for 3 months')
    expect(
      words({ definition: { case: 'discount', value: { discount: percent } }, months: 1 })
    ).toBe('20% off for 1 month')
    expect(
      words({
        definition: {
          case: 'discount',
          value: { discount: { case: 'fixed', value: { currency: 'EUR', amount: '50' } } },
        },
      })
    ).toBe('€50.00 off')
    expect(
      words({
        definition: { case: 'discount', value: { discount: percent, addOnIds: ['sso'] } },
        months: 6,
      })
    ).toBe('20% off add-ons for 6 months')
  })

  it('states credit by its amount', () => {
    expect(
      words({ definition: { case: 'credit', value: { currency: 'EUR', amount: '100' } } })
    ).toBe('€100.00 credit')
  })

  it('names a feature when it is known', () => {
    const feature: Init = {
      definition: { case: 'entitlement', value: { featureId: 'f1' } },
      months: 3,
    }
    expect(words(feature, id => (id === 'f1' ? 'SSO' : undefined))).toBe('SSO for 3 months')
    expect(words(feature)).toBe('Additional features for 3 months')
    expect(words({})).toBeUndefined()
  })
})
