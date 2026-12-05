import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { missingProducts, productOffers } from '@/components/locked/products'
import { EntitlementGrant, FeatureEntitlementSchema } from '@/rpc/api/features/v1/features_pb'

const FINANCE = { code: 'finance', name: 'Finance' }
const SECURITY = { code: 'security', name: 'Security' }
const BILLING_PLUS = { code: 'billing_plus', name: 'Billing Plus' }

const entry = (
  code: string,
  product: { code: string; name: string },
  options: {
    enabled?: boolean
    env?: boolean
    unlisted?: boolean
    limit?: string
    surface?: string
    visibility?: string
  } = {}
) =>
  create(FeatureEntitlementSchema, {
    code,
    name: code.toUpperCase(),
    product,
    enabled: options.enabled ?? false,
    unlisted: options.unlisted ?? false,
    limit: options.limit,
    properties: {
      ...(options.surface ? { surface: options.surface } : {}),
      ...(options.visibility ? { visibility: options.visibility } : {}),
    },
    grantedBy: !options.enabled
      ? EntitlementGrant.UNSPECIFIED
      : options.env
        ? EntitlementGrant.ENVIRONMENT
        : EntitlementGrant.ENTITLEMENT,
  })

const names = (features: { name: string }[]) => features.map(f => f.name)

describe('productOffers', () => {
  it('lists a partly open product, its closed switches missing and its open ones included', () => {
    const offers = missingProducts([
      entry('datev_export', FINANCE, { enabled: true }),
      entry('targets', FINANCE),
    ])
    expect(offers.map(o => o.product.code)).toEqual(['finance'])
    expect(names(offers[0].missing)).toEqual(['TARGETS'])
    expect(names(offers[0].included)).toEqual(['DATEV_EXPORT'])
  })

  it('leaves a fully open product out of the panel, its switches all included', () => {
    const entitlements = [
      entry('mfa_policy', SECURITY, { enabled: true }),
      entry('sso', SECURITY, { enabled: true }),
    ]
    expect(missingProducts(entitlements)).toEqual([])
    const [offer] = productOffers(entitlements)
    expect(names(offer.missing)).toEqual([])
    expect(names(offer.included)).toEqual(['MFA_POLICY', 'SSO'])
  })

  it('never lists a product for its limits', () => {
    const entitlements = [entry('invoicing_entities', BILLING_PLUS, { limit: '1' })]
    expect(missingProducts(entitlements)).toEqual([])
    expect(productOffers(entitlements)).toEqual([])
  })

  it('never lists an API-only switch, nor a product for one', () => {
    const DATA = { code: 'data_platform', name: 'Data Platform' }
    const entitlements = [
      entry('sql_priority', DATA, { surface: 'api' }),
      entry('sql_access', DATA, { enabled: true, surface: 'app' }),
    ]
    expect(missingProducts(entitlements)).toEqual([])
    const [offer] = productOffers(entitlements)
    expect(names(offer.missing)).toEqual([])
    expect(names(offer.included)).toEqual(['SQL_ACCESS'])
  })

  it('ignores an unlisted closed switch', () => {
    const entitlements = [
      entry('mfa_policy', SECURITY, { enabled: true }),
      entry('audit_log', SECURITY, { unlisted: true }),
    ]
    expect(missingProducts(entitlements)).toEqual([])
    expect(names(productOffers(entitlements)[0].included)).toEqual(['MFA_POLICY'])
  })

  it('counts a switch open only by the environment as missing', () => {
    const entitlements = [entry('targets', FINANCE, { enabled: true, env: true })]
    const offers = missingProducts(entitlements)
    expect(names(offers[0].missing)).toEqual(['TARGETS'])
  })

  it('lists an announced switch as coming, never as missing', () => {
    const entitlements = [
      entry('finance_exports', FINANCE, { enabled: true }),
      entry('revenue_recognition', FINANCE, { unlisted: true, visibility: 'announced' }),
    ]
    expect(missingProducts(entitlements)).toEqual([])
    const [offer] = productOffers(entitlements)
    expect(names(offer.coming)).toEqual(['REVENUE_RECOGNITION'])
    expect(names(offer.included)).toEqual(['FINANCE_EXPORTS'])
  })
})
