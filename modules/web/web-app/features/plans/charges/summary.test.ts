import { describe, expect, it } from 'vitest'

import { shapeForKind } from './kinds'
import { summarizeCharge } from './summary'

import type { ChargeShape } from './compile'

const pack = shapeForKind('credit', { feeType: 'credit' }) as ChargeShape
const included = { quantity: 1, creditAmount: '20', unitPrice: '0', term: 'MONTHLY' }

describe('a credit pack line', () => {
  it('says how many products its credit pays for, when it names some', () => {
    const line = (paysForProductIds: string[]) =>
      summarizeCharge(pack, { ...included, paysForProductIds }, { currency: 'EUR' })
    expect(line([])).not.toContain('product')
    expect(line(['prd_a'])).toMatch(/included .*, for 1 product$/)
    expect(line(['prd_a', 'prd_b'])).toMatch(/, for 2 products$/)
  })
})
