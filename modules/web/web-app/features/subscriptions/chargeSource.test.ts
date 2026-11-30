import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { FeeStructure_BillingType } from '@/rpc/api/prices/v1/models_pb'
import {
  ChargeSourceSchema,
  ChargeSource_Kind,
  SubscriptionFeeSchema,
} from '@/rpc/api/subscriptions/v1/models_pb'

import { billingTiming, chargeSourceLabel, chargeSourceLabels, phaseHeading } from './chargeSource'

const source = (kind: ChargeSource_Kind, extra: { phaseLabel?: string } = {}) =>
  create(ChargeSourceSchema, { kind, since: '2026-11-20', ...extra })

describe('chargeSourceLabel', () => {
  it('names the phase, the amendment and its day', () => {
    expect(chargeSourceLabel(source(ChargeSource_Kind.PHASE, { phaseLabel: 'Standard' }))).toBe(
      'Standard phase'
    )
    expect(chargeSourceLabel(source(ChargeSource_Kind.AMENDMENT))).toBe('Amended Nov 20, 2026')
    expect(chargeSourceLabel(source(ChargeSource_Kind.AS_SOLD))).toBe('As sold')
  })

  it('shows nothing while every row is as sold', () => {
    expect(chargeSourceLabels([source(ChargeSource_Kind.AS_SOLD), undefined])).toEqual([
      undefined,
      undefined,
    ])
    expect(
      chargeSourceLabels([source(ChargeSource_Kind.AS_SOLD), source(ChargeSource_Kind.AMENDMENT)])
    ).toEqual(['As sold', 'Amended Nov 20, 2026'])
  })
})

describe('phaseHeading', () => {
  it('reads the phase, its start and its end', () => {
    expect(phaseHeading({ id: 'p', label: 'Standard', from: '2026-10-12', prorated: false })).toBe(
      'Standard · since Oct 12, 2026 · no end date'
    )
    expect(
      phaseHeading({
        id: 'p',
        label: 'Pilot',
        from: '2026-10-12',
        until: '2027-01-12',
        prorated: true,
      })
    ).toBe('Pilot · since Oct 12, 2026 · until Jan 12, 2027 · from inside a period')
    expect(
      phaseHeading({
        id: 'p',
        label: 'Standard',
        from: '2026-10-12',
        until: '2027-06-12',
        prorated: false,
        next: { label: 'Year 2', from: '2027-06-12' },
      })
    ).toBe('Standard · since Oct 12, 2026 · Year 2 from Jun 12, 2027')
  })
})

describe('billingTiming', () => {
  it('reads advance and arrears from the fee', () => {
    expect(
      billingTiming(create(SubscriptionFeeSchema, { fee: { case: 'rate', value: { rate: '1' } } }))
    ).toBe('in advance')
    expect(
      billingTiming(
        create(SubscriptionFeeSchema, {
          fee: {
            case: 'recurring',
            value: { rate: '1', quantity: 1, billingType: FeeStructure_BillingType.ARREAR },
          },
        })
      )
    ).toBe('in arrears')
    expect(billingTiming(undefined)).toBeUndefined()
  })
})
