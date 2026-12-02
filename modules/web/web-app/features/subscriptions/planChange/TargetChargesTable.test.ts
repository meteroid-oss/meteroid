import { describe, expect, it } from 'vitest'

import { listPricePlaceholder, pricesKey, targetPrices } from './TargetChargesTable'

describe('targetPrices', () => {
  it('sends the prices set to a decimal, trimmed, and leaves the others at the list price', () => {
    expect(targetPrices({ platform: ' 79.00 ', seats: '', other: 'abc' })).toEqual([
      { componentId: 'platform', price: '79.00' },
    ])
  })

  it('keys the prices sent whatever their order', () => {
    expect(pricesKey({ b: '2', a: '1' })).toBe(pricesKey({ a: '1', b: '2' }))
    expect(pricesKey({ a: '1', b: 'x' })).toBe('a=1')
  })
})

describe('listPricePlaceholder', () => {
  it('shows the list price with at least two decimals, never rounded', () => {
    expect(listPricePlaceholder('35')).toBe('35.00')
    expect(listPricePlaceholder('29.9')).toBe('29.90')
    expect(listPricePlaceholder('35.000000')).toBe('35.00')
    expect(listPricePlaceholder('0.0025')).toBe('0.0025')
  })

  it('shows none for an amount that is not a price', () => {
    expect(listPricePlaceholder('')).toBeUndefined()
    expect(listPricePlaceholder(undefined)).toBeUndefined()
  })
})
