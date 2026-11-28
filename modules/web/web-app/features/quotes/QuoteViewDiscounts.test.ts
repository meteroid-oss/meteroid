import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { parseRevisionDocument } from '@/features/quotes/detail/revisionDocument'
import {
  couponDurationLabel,
  couponTermsLabel,
  documentGrantChips,
  documentOfferChips,
  withServerCouponOffers,
} from '@/features/quotes/quoteTerms'
import { CouponDiscountSchema } from '@/rpc/api/coupons/v1/models_pb'
import { GrantWindow_Anchor, Grant_Kind } from '@/rpc/api/offers/v1/offers_pb'
import { QuoteCouponOfferSchema, QuoteCouponTermsSchema } from '@/rpc/api/quotes/v1/models_pb'

const discount = create(CouponDiscountSchema, {
  discountType: { case: 'percentage', value: { percentage: '50' } },
})

const launch = create(QuoteCouponOfferSchema, {
  offerId: 'o1',
  offerName: 'Launch',
  grants: [
    {
      grantId: 'g1',
      kind: Grant_Kind.CREDIT,
      window: { anchor: GrantWindow_Anchor.START, duration: { case: 'days', value: 30 } },
      label: '€25 credit',
    },
    {
      grantId: 'g2',
      kind: Grant_Kind.DISCOUNT,
      window: {
        anchor: GrantWindow_Anchor.BILLING_START,
        duration: { case: 'months', value: 3 },
      },
      label: '20% off',
    },
  ],
})

describe('quote coupon duration', () => {
  it('reads months before the periods an older coupon counts', () => {
    expect(couponDurationLabel({ discount, durationMonths: 12 })).toBe('for 12 months')
    expect(couponDurationLabel({ discount, durationMonths: 1 })).toBe('for 1 month')
    expect(couponDurationLabel({ discount, recurringValue: 3 })).toBe('first 3 billing periods')
    expect(couponDurationLabel({ discount, recurringValue: 1 })).toBe('once')
    expect(couponDurationLabel({ discount })).toBe('forever')
  })

  it('gives a code giving an offer no duration, and reads it as its offer', () => {
    expect(couponDurationLabel({})).toBeUndefined()
    const terms = (offer?: typeof launch) =>
      couponTermsLabel(create(QuoteCouponTermsSchema, { code: 'LAUNCH', offer }))
    expect(terms(launch)).toBe('Launch')
    expect(terms()).toBe('Offer')
  })

  it('reads months from a recorded revision', () => {
    const coupon = (terms: object) =>
      parseRevisionDocument(
        JSON.stringify({ coupons: [{ code: 'YC26', discount: { Percentage: '50' }, ...terms }] })
      )?.coupons[0]?.duration
    expect(coupon({ duration_months: 12 })).toBe('For 12 months')
    expect(coupon({ recurring_value: 3 })).toBe('First 3 billing periods')
    expect(coupon({})).toBe('Forever')
  })
})

describe('quote offer chips', () => {
  it('words each grant as the document does, with its window', () => {
    expect(documentGrantChips(launch)).toEqual([
      { key: 'g1', label: '€25 credit · 30 d', tone: 'success' },
      { key: 'g2', label: '20% off · 3 months', tone: 'secondary' },
    ])
  })

  it('names the quote’s offer after its grants', () => {
    expect(documentOfferChips(launch)[2]).toEqual({
      key: 'offer',
      label: 'Offer · Launch',
      tone: 'info',
    })
    const none = create(QuoteCouponOfferSchema, { offerName: 'Empty' })
    expect(documentOfferChips(none)).toHaveLength(1)
  })

  it('takes a code’s offer from the server, keeping the editor’s coupons', () => {
    const editor = [
      create(QuoteCouponTermsSchema, {
        code: 'LAUNCH',
        offer: { offerId: 'o1', offerName: 'Launch' },
      }),
      create(QuoteCouponTermsSchema, { code: 'HALF', discount }),
    ]
    const server = [
      create(QuoteCouponTermsSchema, { code: 'GONE', offer: launch }),
      create(QuoteCouponTermsSchema, { code: 'LAUNCH', offer: launch }),
    ]
    const merged = withServerCouponOffers(editor, server)
    expect(merged.map(t => t.code)).toEqual(['LAUNCH', 'HALF'])
    expect(merged[0].offer?.grants).toHaveLength(2)
    expect(merged[1]).toBe(editor[1])
    expect(withServerCouponOffers(editor, undefined)).toEqual(editor)
  })
})
