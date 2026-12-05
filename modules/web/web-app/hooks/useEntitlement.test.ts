import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { gateProduct, gateState, gatesState } from '@/hooks/useEntitlement'
import { FeatureEntitlementSchema } from '@/rpc/api/features/v1/features_pb'

const gate = (enabled: boolean, unlisted: boolean) =>
  create(FeatureEntitlementSchema, { code: 'beta', enabled, unlisted })

describe('gateState', () => {
  it('opens an enabled gate, unlisted or not', () => {
    expect(gateState([gate(true, false)], 'beta')).toBe('open')
    expect(gateState([gate(true, true)], 'beta')).toBe('open')
  })

  it('hides a closed gate, but at an upgrade entry point where it is listed', () => {
    expect(gateState([gate(false, false)], 'beta')).toBe('hidden')
    expect(gateState([gate(false, false)], 'beta', { upsell: true })).toBe('locked')
    expect(gateState([gate(false, true)], 'beta', { upsell: true })).toBe('hidden')
  })

  it('reads an absent code or an unanswered query as closed, unless it defaults open', () => {
    expect(gateState([gate(false, true)], 'other')).toBe('hidden')
    expect(gateState([gate(false, true)], 'other', { upsell: true })).toBe('locked')
    expect(gateState([], 'beta', { default: true })).toBe('open')
    expect(gateState(undefined, 'beta')).toBe('hidden')
    expect(gateState(undefined, 'beta', { default: true })).toBe('open')
  })
})

describe('gatesState', () => {
  const entry = (code: string, enabled: boolean, unlisted = false) =>
    create(FeatureEntitlementSchema, { code, enabled, unlisted })

  it('opens when any gate is open, hides only when every gate is hidden', () => {
    const open = entry('a', true)
    const hidden = entry('b', false, true)
    const locked = entry('c', false)
    const upsell = { upsell: true }
    expect(gatesState([open, hidden], ['a', 'b'])).toBe('open')
    expect(gatesState([hidden, locked], ['b', 'c'], upsell)).toBe('locked')
    expect(gatesState([hidden, locked], ['b', 'c'])).toBe('hidden')
    expect(gatesState([hidden], ['b'], upsell)).toBe('hidden')
  })

  it('names the product of the first gate that has one', () => {
    const named = create(FeatureEntitlementSchema, {
      code: 'sql',
      enabled: false,
      product: { code: 'data_platform', name: 'Data Platform' },
    })
    expect(gateProduct([entry('x', false), named], ['x', 'sql'])?.name).toBe('Data Platform')
    expect(gateProduct([entry('x', false)], ['x'])).toBeUndefined()
  })
})
