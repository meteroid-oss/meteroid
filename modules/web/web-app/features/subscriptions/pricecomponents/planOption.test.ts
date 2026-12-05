import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { PriceComponentSchema } from '@/rpc/api/pricecomponents/v1/models_pb'
import { PriceSchema } from '@/rpc/api/prices/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

import { newSubscriptionSale } from './planOption'

const standard = { id: 'opt-s', name: 'Standard', alias: 'standard', position: 0 }
const premium = { id: 'opt-p', name: 'Premium', alias: 'premium', position: 1 }

const price = (id: string, currency: string) =>
  create(PriceSchema, {
    id,
    cadence: BillingPeriod.MONTHLY,
    currency,
    pricing: { case: 'ratePricing', value: { rate: '10' } },
  })

// Standard is sold in USD only, Premium in USD and EUR.
const seat = create(PriceComponentSchema, {
  id: 'seat',
  name: 'Seat',
  prices: [price('s-usd', 'USD'), price('p-usd', 'USD'), price('p-eur', 'EUR')],
  optionPrices: [
    { optionId: 'opt-s', priceId: 's-usd' },
    { optionId: 'opt-p', priceId: 'p-usd' },
    { optionId: 'opt-p', priceId: 'p-eur' },
  ],
})
const options = [standard, premium]

describe('newSubscriptionSale', () => {
  it('sells in the customer currency, the first option sold there', () => {
    const sale = newSubscriptionSale(options, [seat], {
      customerCurrency: 'eur',
      planCurrency: 'USD',
    })
    expect(sale).toEqual({ option: premium, currency: 'EUR' })
  })

  it('refuses the option asked when it is not sold in the customer currency', () => {
    const sale = newSubscriptionSale(options, [seat], {
      customerCurrency: 'EUR',
      planCurrency: 'USD',
      handle: 'standard',
    })
    expect(sale.unsold).toEqual({ currency: 'EUR', option: 'Standard' })
  })

  it('names the plan, not its only option, which is never shown', () => {
    const sale = newSubscriptionSale([standard], [seat], {
      customerCurrency: 'EUR',
      planCurrency: 'USD',
      handle: 'standard',
    })
    expect(sale.unsold).toEqual({ currency: 'EUR', option: undefined })
  })

  it('refuses a customer currency the plan is not sold in, never falling back', () => {
    const sale = newSubscriptionSale(options, [seat], {
      customerCurrency: 'CHF',
      planCurrency: 'USD',
    })
    expect(sale.unsold).toEqual({ currency: 'CHF' })
  })

  it('refuses a plan priced in no currency when the customer pays in another', () => {
    const sale = newSubscriptionSale(options, [], { customerCurrency: 'EUR', planCurrency: 'USD' })
    expect(sale.unsold).toEqual({ currency: 'EUR' })
  })

  it('sells a customer without a currency in the plan currency', () => {
    const sale = newSubscriptionSale(options, [seat], { planCurrency: 'USD' })
    expect(sale).toEqual({ option: standard, currency: 'USD' })
  })
})

describe('newSubscriptionSale of a plan billing nothing (ADR-0028)', () => {
  const free = { tenantCurrency: 'CHF', addsCharge: false }

  it('sells in the customer currency, whatever the plan is priced in', () => {
    const sale = newSubscriptionSale(options, [seat], {
      customerCurrency: 'eur',
      planCurrency: 'USD',
      handle: 'standard',
      free,
    })
    expect(sale).toEqual({ option: standard, currency: 'EUR' })
  })

  it('sells a customer without a currency provisionally in the tenant currency', () => {
    const sale = newSubscriptionSale(options, [], { planCurrency: 'USD', free })
    expect(sale).toEqual({ option: standard, currency: 'CHF', provisional: true })
  })

  it('sells in the plan currency when the subscription adds a charge', () => {
    const sale = newSubscriptionSale(options, [], {
      planCurrency: 'USD',
      free: { ...free, addsCharge: true },
    })
    expect(sale).toEqual({ option: standard, currency: 'USD' })
  })
})
