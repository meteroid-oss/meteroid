import { describe, expect, it } from 'vitest'

import { draftTotals, lineAmount } from './draftTotals'

describe('draftTotals', () => {
  it('adds each line’s tax on top of its price', () => {
    const totals = draftTotals([
      { quantity: 12, unitPrice: 25, taxRate: 20 },
      { quantity: 1, unitPrice: 499, taxRate: 20 },
      { quantity: 1, unitPrice: 100, taxRate: 0 },
    ])
    expect(totals.subtotal.toNumber()).toBe(899)
    expect(totals.taxes).toHaveLength(1)
    expect(totals.taxes[0].rate).toBe(20)
    expect(totals.tax.toNumber()).toBeCloseTo(159.8)
    expect(totals.total.toNumber()).toBeCloseTo(1058.8)
  })

  it('spreads the discount over the lines before taxing them', () => {
    const totals = draftTotals(
      [
        { quantity: 1, unitPrice: 100, taxRate: 20 },
        { quantity: 1, unitPrice: 100, taxRate: 10 },
      ],
      50
    )
    expect(totals.discount.toNumber()).toBe(50)
    // 75 at 20% and 75 at 10%
    expect(totals.taxes.map(t => [t.rate, t.amount.toNumber()])).toEqual([
      [10, 7.5],
      [20, 15],
    ])
    expect(totals.total.toNumber()).toBeCloseTo(172.5)
  })

  it('carves the tax out of tax-included prices', () => {
    const totals = draftTotals([{ quantity: 1, unitPrice: 120, taxRate: 20 }], 0, true)
    expect(totals.tax.toNumber()).toBeCloseTo(20)
    expect(totals.total.toNumber()).toBe(120)
  })

  it('never takes off more than the subtotal', () => {
    const totals = draftTotals([{ quantity: 2, unitPrice: 10, taxRate: 20 }], 500)
    expect(totals.discount.toNumber()).toBe(20)
    expect(totals.total.toNumber()).toBe(0)
  })

  it('is zero without lines', () => {
    const totals = draftTotals([], 10)
    expect(totals.subtotal.toNumber()).toBe(0)
    expect(totals.discount.toNumber()).toBe(0)
    expect(totals.total.toNumber()).toBe(0)
  })

  it('reads a line as quantity times unit price', () => {
    expect(lineAmount({ quantity: 1284500, unitPrice: 0.002 }).toNumber()).toBe(2569)
  })
})
