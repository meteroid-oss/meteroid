import { describe, expect, it } from 'vitest'

import {
  APPLIED_NONE,
  appliedFields,
  appliedValue,
  couponValue,
  offerValue,
} from './appliedAtPurchase'

describe('appliedAtPurchase', () => {
  it('reads a link as its offer, its coupon or none', () => {
    expect(appliedValue(undefined)).toBe(APPLIED_NONE)
    expect(appliedValue({ offerId: undefined, couponCode: undefined })).toBe(APPLIED_NONE)
    expect(appliedValue({ offerId: 'ofr_1', couponCode: undefined })).toBe('offer:ofr_1')
    expect(appliedValue({ offerId: undefined, couponCode: 'LAUNCH20' })).toBe('coupon:LAUNCH20')
  })

  it('sends at most one of the offer and the coupon', () => {
    expect(appliedFields(APPLIED_NONE)).toEqual({})
    expect(appliedFields(offerValue('ofr_1'))).toEqual({ offerId: 'ofr_1' })
    expect(appliedFields(couponValue('LAUNCH20'))).toEqual({ couponCode: 'LAUNCH20' })
  })

  it('keeps a coupon code containing the separator', () => {
    expect(appliedFields(couponValue('a:b'))).toEqual({ couponCode: 'a:b' })
    expect(appliedFields(appliedValue({ offerId: undefined, couponCode: 'offer:x' }))).toEqual({
      couponCode: 'offer:x',
    })
  })
})
