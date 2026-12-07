import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  ChargeKind,
  CouponChargesSchema,
  CouponDiscountSchema,
} from '@/rpc/api/coupons/v1/models_pb'
import { OfferRefSchema } from '@/rpc/api/offers/v1/offers_pb'

import { couponAppliesTo, couponGivesLine } from './couponWords'

const percentage = create(CouponDiscountSchema, {
  discountType: { case: 'percentage', value: { percentage: '50' } },
})
const launch = create(OfferRefSchema, { id: 'ofr_1', name: 'Launch' })

describe('what a coupon gives', () => {
  it('names the offer of an offer coupon', () => {
    expect(couponGivesLine({ offer: launch })).toBe('Offer · Launch')
    expect(couponGivesLine({ offer: create(OfferRefSchema, { id: 'ofr_1' }) })).toBe('Offer')
  })

  it('reads a discount coupon with its duration', () => {
    expect(couponGivesLine({ discount: percentage, durationMonths: 12 })).toBe(
      '50% off · for 12 months'
    )
  })
})

describe('what a coupon applies to', () => {
  it('reads an unscoped offer coupon as every plan, a discount coupon with the add-ons', () => {
    expect(couponAppliesTo({ planIds: [], addOnIds: [], offer: launch })).toBe('All plans')
    expect(couponAppliesTo({ planIds: [], addOnIds: [], discount: percentage })).toBe(
      'All plans and add-ons'
    )
    expect(couponAppliesTo({ planIds: ['p1', 'p2'], addOnIds: [], offer: launch })).toBe('2 plans')
  })

  it('ends with the charges a discount is limited to', () => {
    const fixedFees = create(CouponChargesSchema, {
      scope: { case: 'kinds', value: { kinds: [ChargeKind.FIXED] } },
    })
    expect(
      couponAppliesTo({ planIds: [], addOnIds: [], discount: percentage, charges: fixedFees })
    ).toBe('All plans and add-ons · Fixed fees only')
  })
})
