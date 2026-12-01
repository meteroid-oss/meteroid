import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { gateProduct, gateState, gatesState, lockedFeatures } from '@/hooks/useEntitlement'
import { FeatureEntitlementSchema } from '@/rpc/api/features/v1/features_pb'

const gate = (enabled: boolean, unlisted: boolean) =>
  create(FeatureEntitlementSchema, { code: 'beta', enabled, unlisted })

describe('gateState', () => {
  it('opens an enabled gate, unlisted or not', () => {
    expect(gateState([gate(true, false)], 'beta')).toBe('open')
    expect(gateState([gate(true, true)], 'beta')).toBe('open')
  })

  it('hides a closed gate only when it is unlisted', () => {
    expect(gateState([gate(false, false)], 'beta')).toBe('locked')
    expect(gateState([gate(false, true)], 'beta')).toBe('hidden')
  })

  it('never hides an absent code or an unanswered query', () => {
    expect(gateState([gate(false, true)], 'other')).toBe('locked')
    expect(gateState([], 'beta', true)).toBe('open')
    expect(gateState(undefined, 'beta')).toBe('locked')
    expect(gateState(undefined, 'beta', true)).toBe('open')
  })
})

describe('gatesState', () => {
  const entry = (code: string, enabled: boolean, unlisted = false) =>
    create(FeatureEntitlementSchema, { code, enabled, unlisted })

  it('opens when any gate is open, hides only when every gate is hidden', () => {
    const open = entry('a', true)
    const hidden = entry('b', false, true)
    const locked = entry('c', false)
    expect(gatesState([open, hidden], ['a', 'b'])).toBe('open')
    expect(gatesState([hidden, locked], ['b', 'c'])).toBe('locked')
    expect(gatesState([hidden], ['b'])).toBe('hidden')
    expect(gatesState([], [])).toBe('locked')
  })

  it('names the product of the first gate that has one, and leaves hidden features out', () => {
    const named = create(FeatureEntitlementSchema, {
      code: 'sql',
      enabled: false,
      product: { code: 'data_platform', name: 'Data Platform' },
    })
    expect(gateProduct([entry('x', false), named], ['x', 'sql'])?.name).toBe('Data Platform')
    expect(gateProduct([entry('x', false)], ['x'])).toBeUndefined()
    const features = [
      { label: 'SQL', gates: ['sql'] },
      { label: 'Beta', gates: ['beta'] },
      { label: 'Open', gates: ['open'] },
    ]
    const entitlements = [named, entry('beta', false, true), entry('open', true)]
    expect(lockedFeatures(entitlements, features).map(f => f.label)).toEqual(['SQL'])
  })
})
