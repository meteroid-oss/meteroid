import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  EntitlementEffect,
  FeatureKind,
  FeatureSchema,
  LimitCountedBy,
} from '@/rpc/api/entitlements/v1/models_pb'

import {
  rowFieldsDirty,
  rowToForm,
  specFromForm,
  untilOf,
  valueFromForm,
  valueIssue,
} from './rowForm'

const day = (y: number, m: number, d: number) => new Date(y, m - 1, d)

const credits = create(FeatureSchema, {
  id: 'emails',
  name: 'Emails',
  kind: FeatureKind.LIMIT,
  limit: { countedBy: LimitCountedBy.CREDITS, creditUnitId: 'cu_email' },
  policy: {},
})
const events = create(FeatureSchema, {
  id: 'api_calls',
  name: 'API calls',
  kind: FeatureKind.LIMIT,
  limit: { countedBy: LimitCountedBy.EVENTS, metricId: 'bm_1' },
  policy: {},
})

const newRow = (f: typeof credits) =>
  rowToForm(f, undefined, { level: 'feature', effect: EntitlementEffect.SET })

describe('a row of a limit counted from a credit balance', () => {
  it('starts on, where a limit with an amount starts with an empty amount', () => {
    expect(newRow(credits)).toMatchObject({ mode: 'on' })
    expect(newRow(events)).toMatchObject({ mode: 'amount', amount: '' })
  })

  it('saves an on/off value', () => {
    expect(valueFromForm(credits, newRow(credits))).toEqual({
      value: { case: 'booleanValue', value: { enabled: true } },
    })
    expect(valueFromForm(credits, { ...newRow(credits), mode: 'off' })).toEqual({
      value: { case: 'booleanValue', value: { enabled: false } },
    })
    expect(valueIssue(credits, newRow(credits))).toBeUndefined()
  })

  it('never carries a policy override', () => {
    const overriding = { ...newRow(credits), overridePolicy: true }
    expect(specFromForm(credits, overriding).policyOverride).toBeUndefined()
    const capped = { ...newRow(events), amount: '10', overridePolicy: true }
    expect(specFromForm(events, capped).policyOverride).toBeDefined()
  })
})

describe('the credits of a row on a plan version or an add-on', () => {
  it('start empty until the grant is read, and stay out of the row', () => {
    expect(newRow(credits)).toMatchObject({ creditsCycle: '', creditsOnce: '', creditsNew: '' })
    expect(newRow(credits).creditPeriod).toBeUndefined()
    expect(newRow(credits).creditCadence).toBeUndefined()
    expect(specFromForm(credits, { ...newRow(credits), creditsCycle: '1000' })).not.toHaveProperty(
      'creditsCycle'
    )
  })

  it('leave the row unchanged when only they are edited', () => {
    expect(rowFieldsDirty({ creditsCycle: true, creditsOnce: true })).toBe(false)
    expect(rowFieldsDirty({ creditsNew: true, creditPeriod: true, creditCadence: true })).toBe(
      false
    )
    expect(rowFieldsDirty({ creditsCycle: true, mode: true })).toBe(true)
    expect(rowFieldsDirty({})).toBe(false)
  })
})

describe('an override window', () => {
  it('counts its shortcuts in calendar months from its start', () => {
    const validFrom = day(2026, 1, 31)
    expect(untilOf({ ends: '1m', validFrom })).toEqual(day(2026, 2, 28))
    expect(untilOf({ ends: '3m', validFrom })).toEqual(day(2026, 4, 30))
    expect(untilOf({ ends: '12m', validFrom })).toEqual(day(2027, 1, 31))
  })

  it('counts from today without a start, and has no end when it never ends', () => {
    const today = new Date(2026, 5, 10, 15, 30)
    expect(untilOf({ ends: '1m' }, today)).toEqual(day(2026, 7, 10))
    expect(untilOf({ ends: 'never' }, today)).toBeUndefined()
  })

  it('takes a picked date at the start of its day', () => {
    expect(untilOf({ ends: 'date', validUntil: new Date(2026, 2, 1, 18) })).toEqual(day(2026, 3, 1))
  })
})

describe('a temporary override', () => {
  const feature = create(FeatureSchema, { id: 'feat_1', kind: FeatureKind.BOOLEAN })

  it('raises the value for a quarter from its start, with its reason', () => {
    const form = {
      ...rowToForm(feature, undefined, { level: 'feature', effect: EntitlementEffect.RAISE_TO }),
      ends: '3m' as const,
      validFrom: day(2026, 12, 1),
      reason: ' Pilot extension ',
    }
    const spec = specFromForm(feature, form)
    expect(spec.effect).toBe(EntitlementEffect.RAISE_TO)
    expect(spec.validFrom).toBe('2026-12-01T00:00:00.000Z')
    expect(spec.validUntil).toBe('2027-03-01T00:00:00.000Z')
    expect(spec.reason).toBe('Pilot extension')
  })
})
