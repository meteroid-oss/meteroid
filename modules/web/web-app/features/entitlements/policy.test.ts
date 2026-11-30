import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  CalendarUnit,
  FeaturePolicySchema,
  PolicyAtLimit,
  PolicyResets,
} from '@/rpc/api/entitlements/v1/models_pb'

import {
  CREDIT_AT_LIMIT_OPTIONS,
  creditPolicyStatus,
  policyFromForm,
  policyLabel,
  policySchema,
  policyToForm,
} from './model'

describe('policy windows', () => {
  it('keep their unit and interval through the form', () => {
    const hourly = create(FeaturePolicySchema, {
      resets: PolicyResets.CALENDAR,
      period: { unit: CalendarUnit.HOUR, interval: 1 },
      atLimit: PolicyAtLimit.DENY,
      thresholds: [80],
    })
    const form = policyToForm(hourly, 'events')
    expect(form).toMatchObject({ resets: 'CALENDAR', periodUnit: 'HOUR', periodInterval: '1' })
    expect(policyFromForm(form, 'events').period).toEqual({ unit: CalendarUnit.HOUR, interval: 1 })
    expect(policyLabel(hourly, 'events')).toBe(
      'Deny at limit · resets each calendar hour · alerts at 80%'
    )
  })

  it('label several units and drop the period where it does not apply', () => {
    const sliding = create(FeaturePolicySchema, {
      resets: PolicyResets.SLIDING,
      period: { unit: CalendarUnit.WEEK, interval: 2 },
      atLimit: PolicyAtLimit.ALLOW_AND_BILL,
    })
    expect(policyLabel(sliding, 'events')).toBe('Overage allowed · over the last 2 weeks')
    const form = { ...policyToForm(sliding, 'events'), resets: 'BILLING_CYCLE' as const }
    expect(policyFromForm(form, 'events').period).toBeUndefined()
    expect(policySchema.safeParse({ ...form, resets: 'FIXED', periodInterval: '0' }).success).toBe(
      false
    )
  })
})

describe('a limit counted from credits', () => {
  it('offers exactly deny access and allow overage', () => {
    expect(CREDIT_AT_LIMIT_OPTIONS.map(([, label]) => label)).toEqual([
      'Deny access',
      'Allow overage',
    ])
  })

  it('defaults to deny access, never resets and takes no grace or alerts', () => {
    const form = policyToForm(undefined, 'credits')
    expect(form).toMatchObject({ resets: 'NEVER', atLimit: 'DENY_NEW', thresholds: '' })
    expect(policySchema.safeParse(form).success).toBe(true)
    expect(policyFromForm(form, 'credits')).toEqual({
      resets: PolicyResets.NEVER,
      atLimit: PolicyAtLimit.DENY_NEW,
      gracePct: 0,
      thresholds: [],
    })
  })

  it('keeps allow overage through the form, whatever else the form holds', () => {
    const allowing = create(FeaturePolicySchema, {
      resets: PolicyResets.NEVER,
      atLimit: PolicyAtLimit.ALLOW_AND_BILL,
    })
    const form = { ...policyToForm(allowing, 'credits'), gracePct: '10', thresholds: '80' }
    expect(form.atLimit).toBe('ALLOW_AND_BILL')
    expect(policyFromForm(form, 'credits')).toEqual({
      resets: PolicyResets.NEVER,
      atLimit: PolicyAtLimit.ALLOW_AND_BILL,
      gracePct: 0,
      thresholds: [],
    })
  })

  it('reads its choice in the words of the form, wherever it shows', () => {
    const allowing = create(FeaturePolicySchema, { atLimit: PolicyAtLimit.ALLOW_AND_BILL })
    expect(policyLabel(undefined, 'credits')).toBe('Deny access')
    expect(policyLabel(allowing, 'credits')).toBe('Allow overage')
    expect(creditPolicyStatus(undefined)).toBe('Deny access')
    expect(creditPolicyStatus(allowing)).toBe('Allow overage')
  })

  it('allows overage by default where denying access is not available', () => {
    expect(policyToForm(undefined, 'credits', { creditDeny: false }).atLimit).toBe('ALLOW_AND_BILL')
    expect(policyToForm(undefined, 'credits', { creditDeny: true }).atLimit).toBe('DENY_NEW')
    // A stored choice reads as stored.
    const denying = create(FeaturePolicySchema, {
      resets: PolicyResets.NEVER,
      atLimit: PolicyAtLimit.DENY_NEW,
    })
    expect(policyToForm(denying, 'credits', { creditDeny: false }).atLimit).toBe('DENY_NEW')
    expect(policyToForm(undefined, 'events', { creditDeny: false }).atLimit).toBe('DENY')
  })
})
