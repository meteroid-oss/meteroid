import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  couponDurationLabel,
  couponGivesLabel,
} from '@/features/productCatalog/coupons/discountLabel'
import { CouponDiscountSchema } from '@/rpc/api/coupons/v1/models_pb'
import { OfferRefSchema } from '@/rpc/api/offers/v1/offers_pb'

describe('coupon duration', () => {
  it('reads months, once and forever', () => {
    expect(couponDurationLabel({ durationMonths: 12 })).toBe('For 12 months')
    expect(couponDurationLabel({ durationMonths: 1 })).toBe('For 1 month')
    expect(couponDurationLabel({ recurringValue: 1 })).toBe('Once')
    expect(couponDurationLabel({})).toBe('Forever')
  })

  it('keeps the invoices an older coupon counts', () => {
    expect(couponDurationLabel({ recurringValue: 6 })).toBe('First 6 invoices')
  })
})

describe('what a coupon gives', () => {
  const percentage = create(CouponDiscountSchema, {
    discountType: { case: 'percentage', value: { percentage: '20' } },
  })
  const launch = create(OfferRefSchema, { id: 'ofr_1', name: 'Launch' })

  it('names the offer of a coupon without a discount', () => {
    expect(couponGivesLabel({ offer: launch })).toBe('Launch')
  })

  it('reads the discount of a coupon having one', () => {
    expect(couponGivesLabel({ discount: percentage })).toBe('20% off')
    expect(couponGivesLabel({ discount: percentage, offer: launch })).toBe('20% off')
  })
})
