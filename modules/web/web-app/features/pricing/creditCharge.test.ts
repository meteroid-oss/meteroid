import { describe, expect, it } from 'vitest'

import { creditChargeKind, creditChargeLabel, creditChargeName } from './creditCharge'

describe('creditChargeLabel', () => {
  it('names a charge by whether it is sold and how often it grants', () => {
    expect(creditChargeLabel(false, false)).toBe('Included credits')
    expect(creditChargeLabel(false, true)).toBe('Included credits · once')
    expect(creditChargeLabel(true, false)).toBe('Credit pack')
    expect(creditChargeLabel(true, true)).toBe('Credit pack')
  })
})

describe('creditChargeName', () => {
  it('calls a free charge included credits, once or every period', () => {
    expect(creditChargeName('0', false)).toBe('Included credits')
    expect(creditChargeName('0.00', true)).toBe('Included credits · once')
    expect(creditChargeName('', false)).toBe('Included credits')
  })

  it('calls a sold charge a credit pack, once or every period', () => {
    expect(creditChargeName('49.99', false)).toBe('Credit pack')
    expect(creditChargeName('10', true)).toBe('Credit pack')
  })
})

describe('creditChargeKind', () => {
  it('names the charge by its price alone', () => {
    expect(creditChargeKind('0')).toBe('Included credits')
    expect(creditChargeKind('')).toBe('Included credits')
    expect(creditChargeKind('49.99')).toBe('Credit pack')
  })
})
