import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { PriceSchema } from '@/rpc/api/prices/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

import {
  chargeOfPrice,
  discountedCharge,
  lineKindLabel,
  percentBelow,
  productPriceChoices,
  singleAmount,
  timingChoices,
  validPercent,
} from './priceChoices'

import type { ChargeShape } from '@/features/plans/charges/compile'

const rate = (id: string, amount: string, currency = 'USD', cadence = BillingPeriod.MONTHLY) =>
  create(PriceSchema, {
    id,
    productId: 'p1',
    currency,
    cadence,
    pricing: { case: 'ratePricing', value: { rate: amount } },
  })

const seat = (id: string, unitRate: string) =>
  create(PriceSchema, {
    id,
    productId: 'p1',
    currency: 'USD',
    cadence: BillingPeriod.MONTHLY,
    pricing: { case: 'slotPricing', value: { unitRate } },
  })

describe('productPriceChoices', () => {
  it('lists the currency first, by cadence, the others apart, without those listed', () => {
    const prices = [
      rate('annual', '4990', 'USD', BillingPeriod.ANNUAL),
      rate('eur', '459', 'EUR'),
      rate('plan', '499'),
      rate('quarter', '1397', 'USD', BillingPeriod.QUARTERLY),
      seat('seat', '25'),
    ]
    const choices = productPriceChoices(prices, 'usd', 'rate', ['plan'])
    expect(choices.usable.map(p => p.id)).toEqual(['quarter', 'annual'])
    expect(choices.otherCurrencies.map(p => p.id)).toEqual(['eur'])
  })

  it('leaves archived prices out', () => {
    const archived = rate('old', '10')
    archived.archivedAt = '2026-01-01'
    expect(productPriceChoices([archived], 'USD', 'rate').usable).toEqual([])
  })
})

describe('singleAmount and discountedCharge', () => {
  it('reads and discounts a flat fee', () => {
    const charge = { feeType: 'rate' as const, formData: { term: 'MONTHLY', rate: '200' } }
    expect(singleAmount(charge)).toBe('200')
    expect(discountedCharge(charge, '10')?.formData.rate).toBe('180')
  })

  it('discounts a price per seat, not seats priced in tiers', () => {
    const perSeat = {
      feeType: 'slot' as const,
      formData: { seatModel: 'per_unit', unitRate: '25' },
    }
    expect(discountedCharge(perSeat, '20')?.formData.unitRate).toBe('20')
    const tiered = { feeType: 'slot' as const, formData: { seatModel: 'tiered', rows: [] } }
    expect(singleAmount(tiered)).toBeUndefined()
    expect(discountedCharge(tiered, '20')).toBeUndefined()
  })

  it('discounts a one-off fee of one unit only', () => {
    const one = { feeType: 'oneTime' as const, formData: { unitPrice: '50', quantity: 1 } }
    expect(discountedCharge(one, '50')?.formData.unitPrice).toBe('25')
    const three = { feeType: 'oneTime' as const, formData: { unitPrice: '50', quantity: 3 } }
    expect(singleAmount(three)).toBeUndefined()
  })

  it('refuses a percent out of range', () => {
    const charge = { feeType: 'rate' as const, formData: { rate: '200' } }
    expect(validPercent('0')).toBe(false)
    expect(validPercent('101')).toBe(false)
    expect(validPercent('12.5')).toBe(true)
    expect(discountedCharge(charge, '150')).toBeUndefined()
  })

  it('reads a custom price under the list one as a percent off', () => {
    expect(percentBelow('25', '20')).toBe('20')
    expect(percentBelow('25', '30')).toBe('')
    expect(percentBelow(undefined, '30')).toBe('')
  })
})

describe('chargeOfPrice', () => {
  it('keeps the price values, its cadence and the charge structure', () => {
    const charge = chargeOfPrice(seat('s', '25'), 'slot', { slotUnitName: 'Editors' })
    expect(charge.feeType).toBe('slot')
    expect(charge.formData.unitRate).toBe('25')
    expect(charge.formData.term).toBe('MONTHLY')
    expect(charge.formData.slotUnitName).toBe('Editors')
  })
})

describe('timingChoices', () => {
  const shape = (s: Partial<ChargeShape>): ChargeShape => ({
    source: 'fixed',
    model: 'flat',
    recurrence: 'recurring',
    billing: 'advance',
    ...s,
  })
  const disabled = <T extends string>(choices: { value: T; disabled: boolean }[]) =>
    choices.filter(c => c.disabled).map(c => c.value)

  it('keeps a flat rate in advance and recurring', () => {
    const { frequency, billing } = timingChoices(shape({}), { feeType: 'rate' })
    expect(disabled(billing)).toEqual(['arrears'])
    expect(disabled(frequency)).toEqual(['ONCE'])
  })

  it('lets a fee of no fixed kind bill once or in arrears', () => {
    const { frequency, billing } = timingChoices(shape({}))
    expect(disabled(billing)).toEqual([])
    expect(disabled(frequency)).toEqual([])
  })

  it('bills usage in arrears and seats in advance, every period, with the reason', () => {
    const usage = timingChoices(
      shape({ source: 'metered', model: 'per_unit', billing: 'arrears' }),
      { feeType: 'usage' }
    )
    expect(disabled(usage.billing)).toEqual(['advance'])
    expect(usage.billing[0].reason).toMatch(/after it happens/)
    expect(disabled(usage.frequency)).toEqual(['ONCE'])
    const seats = timingChoices(shape({ source: 'seats', model: 'per_unit' }), { feeType: 'slot' })
    expect(disabled(seats.billing)).toEqual(['arrears'])
    expect(seats.frequency.find(f => f.value === 'SEMIANNUAL')?.disabled).toBe(false)
  })

  it('keeps a one-off fee once', () => {
    const { frequency, billing } = timingChoices(shape({ recurrence: 'one_time' }), {
      feeType: 'oneTime',
    })
    expect(disabled(frequency)).toEqual(['MONTHLY', 'QUARTERLY', 'SEMIANNUAL', 'ANNUAL'])
    expect(disabled(billing)).toEqual(['advance', 'arrears'])
  })
})

describe('lineKindLabel', () => {
  it('names a line by its fee type', () => {
    expect(lineKindLabel('slot')).toBe('Seats')
    expect(lineKindLabel('extraRecurring')).toBe('Fixed fee')
    expect(lineKindLabel('capacity')).toBe('Usage levels')
  })
})
