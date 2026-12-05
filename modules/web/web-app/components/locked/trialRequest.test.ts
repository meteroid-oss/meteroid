import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { FeatureEntitlementSchema } from '@/rpc/api/features/v1/features_pb'

import { trialFeatures } from './trialRequest'

const feature = (code: string, product: string, enabled: boolean) =>
  create(FeatureEntitlementSchema, { code, enabled, product: { code: product, name: product } })

describe('trialFeatures', () => {
  const entitlements = [
    feature('signals', 'intelligence', false),
    feature('targets', 'intelligence', true),
    feature('sso', 'security', true),
  ]

  it('asks for the locked features of the product', () => {
    expect(trialFeatures(entitlements, 'intelligence').map(e => e.code)).toEqual(['signals'])
  })

  it('asks for all of it when none is locked', () => {
    expect(trialFeatures(entitlements, 'security').map(e => e.code)).toEqual(['sso'])
  })

  it('asks for nothing without a product', () => {
    expect(trialFeatures(entitlements, undefined)).toEqual([])
    expect(trialFeatures(undefined, 'security')).toEqual([])
  })
})
