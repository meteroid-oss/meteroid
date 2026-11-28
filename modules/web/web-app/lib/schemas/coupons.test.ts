import { describe, expect, it } from 'vitest'

import { createCouponSchema, editComponentSchema } from '@/lib/schemas/coupons'

const percentage = (code: string) => ({
  code,
  gives: 'discount',
  discountType: 'percentage',
  percentage: 10,
  duration: 'forever',
})
const credit = (code: string) => ({
  code,
  gives: 'discount',
  discountType: 'credit',
  creditAmount: '10',
  currency: 'EUR',
  duration: 'forever',
})
const codeIssues = (input: unknown) => {
  const result = createCouponSchema.safeParse(input)
  return result.success ? [] : result.error.issues.filter(issue => issue.path[0] === 'code')
}

describe('coupon code', () => {
  it('accepts the 1 to 64 characters the server accepts', () => {
    expect(codeIssues(percentage('A'))).toEqual([])
    expect(codeIssues(percentage('x'.repeat(64)))).toEqual([])
    expect(codeIssues(percentage('WELCOME 2026'))).toEqual([])
  })

  it('refuses an empty or longer code', () => {
    expect(codeIssues(percentage(''))).toHaveLength(1)
    expect(codeIssues(percentage('   '))).toHaveLength(1)
    expect(codeIssues(percentage('x'.repeat(65)))).toHaveLength(1)
  })

  it('sends the code without surrounding whitespace', () => {
    const result = createCouponSchema.safeParse(percentage('  LAUNCH20 '))
    expect(result.success && result.data.code).toBe('LAUNCH20')
  })

  it('limits a promotional credit code to letters, digits, hyphens and underscores', () => {
    expect(codeIssues(credit('welcome_10-B'))).toEqual([])
    expect(codeIssues(credit('WELCOME 2026'))).toHaveLength(1)
    expect(codeIssues(credit('CAFÉ'))).toHaveLength(1)
  })
})

describe('coupon duration', () => {
  const issues = (input: unknown) => {
    const result = createCouponSchema.safeParse(input)
    return result.success ? [] : result.error.issues.map(issue => issue.path[0])
  }

  it('asks the months only of a coupon lasting months', () => {
    expect(issues({ ...percentage('A'), duration: 'once' })).toEqual([])
    expect(issues({ ...percentage('A'), duration: 'months' })).toEqual(['durationMonths'])
    expect(issues({ ...percentage('A'), duration: 'months', durationMonths: 12 })).toEqual([])
    expect(issues({ ...percentage('A'), duration: 'months', durationMonths: 0 })).toEqual([
      'durationMonths',
    ])
  })
})

describe('offer coupon', () => {
  const offer = { code: 'LAUNCH50', gives: 'offer', offerId: 'ofr_1', reusable: true }

  it('asks an offer and nothing of a discount', () => {
    const result = createCouponSchema.safeParse(offer)
    expect(result.success).toBe(true)
    expect(result.success && result.data).toMatchObject({ gives: 'offer', offerId: 'ofr_1' })
  })

  it('drops the discount fields left in the form from a switch', () => {
    const result = createCouponSchema.safeParse({
      ...offer,
      discountType: 'percentage',
      percentage: 10,
      duration: 'months',
      addOnIds: ['add_1'],
    })
    expect(result.success && result.data).toEqual({
      code: 'LAUNCH50',
      gives: 'offer',
      offerId: 'ofr_1',
      reusable: true,
    })
  })

  it('refuses one without an offer', () => {
    const result = createCouponSchema.safeParse({ ...offer, offerId: '' })
    expect(result.success ? [] : result.error.issues.map(issue => issue.path[0])).toEqual([
      'offerId',
    ])
  })

  it('checks the validity window of either shape', () => {
    const window = { validFrom: new Date('2027-02-01'), expiresAt: new Date('2027-01-01') }
    const issues = (input: unknown) => {
      const result = editComponentSchema.safeParse(input)
      return result.success ? [] : result.error.issues.map(issue => issue.path[0])
    }
    expect(issues({ gives: 'offer', offerId: 'ofr_1', ...window })).toEqual(['expiresAt'])
    expect(
      issues({ gives: 'discount', discountType: 'percentage', percentage: 10, ...window })
    ).toEqual(['expiresAt'])
  })
})
