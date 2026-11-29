import { describe, expect, it } from 'vitest'

import { CouponDiscount_CreditScope } from '@/rpc/api/coupons/v1/models_pb'

import {
  couponDate,
  couponDiscountOf,
  couponTermsSummary,
  fixedDiscountOf,
  otherAmountsOf,
  parseCouponDate,
} from './couponTerms'

describe('coupon dates', () => {
  it('sends the picked day as that day in UTC, whatever the viewer zone', () => {
    expect(couponDate(new Date(2026, 11, 1))).toBe('2026-12-01T00:00:00Z')
    expect(couponDate(undefined)).toBeUndefined()
  })

  it('reads a saved UTC date back as the same calendar day', () => {
    const day = parseCouponDate('2026-12-01T00:00:00+00:00')
    expect([day?.getFullYear(), day?.getMonth(), day?.getDate(), day?.getHours()]).toEqual([
      2026, 11, 1, 0,
    ])
    expect(couponDate(parseCouponDate('2026-12-01T15:30:00Z'))).toBe('2026-12-01T15:30:00Z')
    expect(parseCouponDate('')).toBeUndefined()
  })
})

describe('fixed amounts per currency', () => {
  it('sends the main amount, the other currencies beside it', () => {
    expect(
      fixedDiscountOf('20', 'USD', [
        { currency: 'EUR', amount: ' 18 ' },
        { currency: 'USD', amount: '20' },
        { currency: '', amount: '' },
      ])
    ).toEqual({ amount: '20', currency: 'USD', amounts: [{ currency: 'EUR', amount: '18' }] })
  })

  it('reads a saved discount back as its other currencies', () => {
    expect(
      otherAmountsOf({
        currency: 'USD',
        amounts: [
          { currency: 'USD', amount: '20' },
          { currency: 'BRL', amount: '99' },
        ] as never,
      })
    ).toEqual([{ currency: 'BRL', amount: '99' }])
  })
})

describe('couponTermsSummary', () => {
  const NAMES: Record<string, string> = { BR: 'Brazil' }
  const name = (code: string) => NAMES[code] ?? code

  it('says nothing when no condition is set', () => {
    expect(couponTermsSummary({ otherAmounts: [], addOnCount: 0 })).toBe('')
  })

  it('reads every condition set in one line', () => {
    expect(
      couponTermsSummary(
        {
          validFrom: new Date(2026, 11, 1),
          otherAmounts: [{ currency: 'EUR', amount: '10' }],
          eligibility: { countries: ['BR'], properties: [] },
        },
        name
      )
    ).toBe('From 1 Dec · EUR 10 · Brazil only')
  })

  it('reads the limits and the credit terms', () => {
    expect(
      couponTermsSummary({
        expiresAt: new Date(2027, 0, 3),
        redemptionLimit: 100,
        reusable: true,
        creditExpiresInDays: 30,
        creditSubscriptionOnly: true,
      })
    ).toBe(
      'Until 3 Jan · Max 100 redemptions · Reusable · Credit expires after 30 days · One subscription only'
    )
  })

  it('reads a cleared number input as unset', () => {
    expect(
      couponTermsSummary({
        redemptionLimit: '' as unknown as number,
        creditExpiresInDays: '' as unknown as number,
        reusable: false,
      })
    ).toBe('')
  })

  it('names the properties a rule asks', () => {
    expect(
      couponTermsSummary(
        {
          addOnCount: 2,
          eligibility: {
            countries: ['BR'],
            properties: [{ key: 'student', values: ['verified'] }],
          },
        },
        name
      )
    ).toBe('2 add-ons · Only customers in Brazil whose student is verified')
  })
})

describe('the discount sent', () => {
  it('sends each kind as its case', () => {
    expect(couponDiscountOf({ discountType: 'percentage', percentage: '20' })).toEqual({
      discountType: { case: 'percentage', value: { percentage: '20' } },
    })
    expect(
      couponDiscountOf({
        discountType: 'fixed',
        amount: '10',
        currency: 'USD',
        otherAmounts: [{ currency: 'EUR', amount: '9' }],
      })
    ).toEqual({
      discountType: {
        case: 'fixed',
        value: { amount: '10', currency: 'USD', amounts: [{ currency: 'EUR', amount: '9' }] },
      },
    })
  })

  it('scopes a credit to the subscription only when asked', () => {
    const credit = { discountType: 'credit' as const, creditAmount: '50', currency: 'EUR' }
    expect(couponDiscountOf(credit)).toEqual({
      discountType: {
        case: 'credit',
        value: {
          amount: '50',
          currency: 'EUR',
          expiresInDays: undefined,
          scope: CouponDiscount_CreditScope.CUSTOMER,
        },
      },
    })
    expect(
      couponDiscountOf({ ...credit, creditExpiresInDays: 30, creditSubscriptionOnly: true })
    ).toMatchObject({
      discountType: {
        value: { expiresInDays: 30, scope: CouponDiscount_CreditScope.SUBSCRIPTION },
      },
    })
  })
})
