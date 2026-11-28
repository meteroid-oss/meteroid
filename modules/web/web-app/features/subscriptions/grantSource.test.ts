import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  SubscriptionGrantSchema,
  SubscriptionGrant_Source,
  SubscriptionGrant_Status,
} from '@/rpc/api/offers/v1/offers_pb'

import { canEndGrant, grantSource, grantSourceText } from './grantSource'

import type { MessageInitShape } from '@bufbuild/protobuf'

const grant = (init: MessageInitShape<typeof SubscriptionGrantSchema>) =>
  create(SubscriptionGrantSchema, init)

describe('grantSource', () => {
  it('names a code and its offer', () => {
    const coupon = grant({
      source: SubscriptionGrant_Source.COUPON,
      couponCode: 'LAUNCH50',
      offerName: 'Launch',
    })
    expect(grantSource(coupon)).toEqual({ label: 'Coupon', code: 'LAUNCH50', offerName: 'Launch' })
    expect(grantSourceText(coupon)).toBe('Coupon LAUNCH50 · Launch')
  })

  it('names the source and the offer otherwise', () => {
    expect(
      grantSourceText(grant({ source: SubscriptionGrant_Source.PLAN, offerName: 'Pro start' }))
    ).toBe('Plan · Pro start')
    expect(grantSourceText(grant({ source: SubscriptionGrant_Source.OPERATOR }))).toBe('Given')
  })

  it('ignores a code on a grant not given by a code', () => {
    expect(
      grantSourceText(
        grant({ source: SubscriptionGrant_Source.RETENTION, couponCode: 'STAY', offerName: 'Stay' })
      )
    ).toBe('Retention · Stay')
  })
})

describe('canEndGrant', () => {
  const ref = { target: { case: 'appliedCouponId' as const, value: 'ac_1' } }

  it('ends a scheduled or active grant that wrote something', () => {
    expect(canEndGrant(grant({ status: SubscriptionGrant_Status.ACTIVE, refs: [ref] }))).toBe(true)
    expect(canEndGrant(grant({ status: SubscriptionGrant_Status.SCHEDULED, refs: [ref] }))).toBe(
      true
    )
  })

  it('refuses one that wrote nothing, ended or was withdrawn', () => {
    expect(canEndGrant(grant({ status: SubscriptionGrant_Status.ACTIVE, refs: [] }))).toBe(false)
    expect(canEndGrant(grant({ status: SubscriptionGrant_Status.ENDED, refs: [ref] }))).toBe(false)
    expect(canEndGrant(grant({ status: SubscriptionGrant_Status.WITHDRAWN, refs: [ref] }))).toBe(
      false
    )
  })
})
