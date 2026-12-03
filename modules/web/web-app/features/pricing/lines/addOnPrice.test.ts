import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { AddOnSchema } from '@/rpc/api/addons/v1/models_pb'
import { PriceSchema } from '@/rpc/api/prices/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

import { addOnBilledPrice, addOnOtherPrices, addOnPriceIn } from './addOnPrice'

const price = (id: string, currency: string, cadence: BillingPeriod, rate: string) =>
  create(PriceSchema, {
    id,
    productId: 'p',
    currency,
    cadence,
    pricing: { case: 'ratePricing', value: { rate } },
  })

const eurMonthly = price('eur-m', 'EUR', BillingPeriod.MONTHLY, '280')
const usdMonthly = price('usd-m', 'USD', BillingPeriod.MONTHLY, '300')
const usdAnnual = price('usd-y', 'USD', BillingPeriod.ANNUAL, '3000')
const addOn = create(AddOnSchema, {
  id: 'a',
  name: 'Priority support',
  price: eurMonthly,
  prices: [eurMonthly, usdMonthly, usdAnnual],
})

describe('addOnPriceIn', () => {
  it('takes the price in the currency on the cadence, not the first price', () => {
    expect(addOnPriceIn(addOn, 'USD', BillingPeriod.MONTHLY)?.id).toBe('usd-m')
    expect(addOnPriceIn(addOn, 'USD', BillingPeriod.ANNUAL)?.id).toBe('usd-y')
  })

  it('falls back to the first in the currency, then to its first price', () => {
    expect(addOnPriceIn(addOn, 'USD', BillingPeriod.QUARTERLY)?.id).toBe('usd-m')
    expect(addOnPriceIn(addOn, 'GBP')?.id).toBe('eur-m')
  })

  it('lists its other prices in the currency', () => {
    expect(addOnOtherPrices(addOn, 'USD', usdMonthly).map(p => p.id)).toEqual(['usd-y'])
  })
})

describe('addOnBilledPrice', () => {
  it('bills the cadence chosen', () => {
    const billed = addOnBilledPrice(
      addOn,
      { parameterization: { billingPeriod: BillingPeriod.ANNUAL } },
      'USD',
      BillingPeriod.MONTHLY
    )
    expect(billed?.id).toBe('usd-y')
  })

  it('bills its own price over the catalog', () => {
    const billed = addOnBilledPrice(
      addOn,
      {
        priceOverride: {
          name: 'Priority support',
          feeType: 'rate',
          formData: { term: 'MONTHLY', rate: '250' },
        },
      },
      'USD',
      BillingPeriod.MONTHLY
    )
    expect(billed?.pricing.case).toBe('ratePricing')
    expect(billed?.pricing.value).toMatchObject({ rate: '250' })
    expect(billed?.currency).toBe('USD')
  })
})
