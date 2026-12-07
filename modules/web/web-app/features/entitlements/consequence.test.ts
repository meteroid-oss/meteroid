import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  CheckReason,
  EntitlementEffect,
  EntitlementLevel,
  EntitlementSchema,
  EntitlementValueSchema,
  FeatureKind,
  FeatureSchema,
  LimitCountedBy,
} from '@/rpc/api/entitlements/v1/models_pb'
import { ResourceTypeSchema } from '@/rpc/api/resources/v1/models_pb'

import {
  EFFECT,
  addOnOutcome,
  creditsLeftLabel,
  hasLimitAmount,
  isCreditCounted,
  isCreditDepleted,
  isOnOff,
  levelOptions,
  reasonLabel,
  rowPhrase,
  rowsLines,
} from './model'

const site = create(ResourceTypeSchema, {
  id: 'rt_site',
  code: 'site',
  name: 'Site',
  pluralName: 'Sites',
  keys: ['site_id'],
})
const types = new Map([[site.id, site]])
const feature = create(FeatureSchema, {
  id: 'f',
  name: 'Seats',
  kind: FeatureKind.LIMIT,
  limit: { countedBy: LimitCountedBy.APP },
  levelResourceTypeId: site.id,
})
const row = (limit: string, effect: EntitlementEffect, level: EntitlementLevel) =>
  create(EntitlementSchema, {
    featureId: feature.id,
    effect,
    level,
    value: { value: { case: 'meteredValue', value: { enabled: true, limit } } },
  })

describe("a plan's rows across all resources", () => {
  it('read as the level and the value, not as a cap', () => {
    const rows = [
      row('50', EntitlementEffect.SET, EntitlementLevel.FEATURE),
      row('500', EntitlementEffect.SET, EntitlementLevel.CUSTOMER),
    ]
    const lines = rowsLines(rows, feature, types, 'Pro')
    expect(lines).toEqual([
      { label: 'Every site on Pro', value: '50' },
      { label: 'Total across sites on Pro', value: '500' },
    ])
  })

  it('keep the cap wording for a Cap at row only', () => {
    const cap = row('500', EntitlementEffect.CAP_AT, EntitlementLevel.CUSTOMER)
    expect(rowPhrase(cap, feature)).toBe(`${EFFECT[EntitlementEffect.CAP_AT].label} 500`)
    expect(rowPhrase(row('500', EntitlementEffect.SET, EntitlementLevel.CUSTOMER), feature)).toBe(
      '500'
    )
  })
})

describe('a limit counted from a credit balance', () => {
  const credits = create(FeatureSchema, {
    id: 'emails',
    name: 'Emails',
    kind: FeatureKind.LIMIT,
    limit: { countedBy: LimitCountedBy.CREDITS, creditUnitId: 'cu_email' },
  })
  const unit = { name: 'Email credit', pluralName: 'Email credits' }
  const onOff = (enabled: boolean) =>
    create(EntitlementValueSchema, { value: { case: 'booleanValue', value: { enabled } } })
  const switchRow = (enabled: boolean, effect: EntitlementEffect) =>
    create(EntitlementSchema, { featureId: credits.id, effect, value: onOff(enabled) })

  it('takes on or off, without an amount', () => {
    expect(isCreditCounted(credits)).toBe(true)
    expect(isOnOff(credits)).toBe(true)
    expect(hasLimitAmount(credits)).toBe(false)
    expect(hasLimitAmount(feature)).toBe(true)
    expect(isOnOff(feature)).toBe(false)
  })

  it('has rows on the customer level only', () => {
    expect(levelOptions(credits, 'customer', undefined, [site])).toEqual(['feature'])
    expect(levelOptions(credits, 'plan', undefined, [site])).toEqual(['feature'])
  })

  it("is turned on by an add-on's Add row", () => {
    const add = switchRow(true, EntitlementEffect.ADD)
    expect(rowPhrase(add, credits)).toBe('On')
    expect(addOnOutcome(onOff(false), add, credits, false)).toBe('Off → On')
    const raise = switchRow(true, EntitlementEffect.RAISE_TO)
    expect(addOnOutcome(onOff(true), raise, credits, false)).toBe('On · unchanged')
  })

  it('reads its balance in the unit', () => {
    expect(creditsLeftLabel('600', unit)).toBe('600 Email credits left')
    expect(creditsLeftLabel('1', unit)).toBe('1 Email credit left')
    expect(creditsLeftLabel('2.5', undefined)).toBe('2.5 credits left')
    expect(isCreditDepleted('0')).toBe(true)
    expect(isCreditDepleted('0.01')).toBe(false)
    expect(isCreditDepleted(undefined)).toBe(false)
  })

  it('words a refusal as a shortfall', () => {
    expect(reasonLabel(CheckReason.CREDIT_EXHAUSTED, undefined, true)).toBe('Not enough credits')
    expect(reasonLabel(CheckReason.CREDIT_EXHAUSTED, undefined)).toBe('Credit exhausted')
  })
})
