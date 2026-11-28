import { describe, expect, it } from 'vitest'

import { formDataToProtoPricing, protoPricingToFormData } from './mapping'
import { CreditPricingSchema } from './schemas'

const pack = (overrides: Record<string, unknown> = {}) =>
  CreditPricingSchema.parse({
    unitPrice: '0',
    quantity: 1,
    creditAmount: '20',
    expiryUnit: 'BILLING_PERIOD',
    paysForProductIds: ['prd_bandwidth'],
    ...overrides,
  })

describe('a credit pack paying for some products', () => {
  it('keeps the products it names both ways', () => {
    const pricing = formDataToProtoPricing('credit', pack())
    expect(pricing).toMatchObject({ value: { paysForProductIds: ['prd_bandwidth'] } })
    expect(protoPricingToFormData(pricing)?.data).toMatchObject({
      paysForProductIds: ['prd_bandwidth'],
    })
  })

  it('names none when its credit is in a credit unit', () => {
    const pricing = formDataToProtoPricing('credit', pack({ grantCreditUnitId: 'cru_credits' }))
    expect(pricing).toMatchObject({ value: { paysForProductIds: [] } })
  })
})
