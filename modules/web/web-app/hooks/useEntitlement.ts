import { callUnaryMethod, createQueryOptions, useTransport } from '@connectrpc/connect-query'
import { useQuery } from '@tanstack/react-query'

import { useTypedParams } from '@/lib/utils/params'
import { getFeatures } from '@/rpc/api/features/v1/features-FeaturesService_connectquery'

import type { FeatureEntitlement, FeatureProduct } from '@/rpc/api/features/v1/features_pb'

/**
 * The gate codes core reads, or that more than one module reads. A module keeps the codes only it
 * reads in its own `gates.ts`.
 */
export const entitlementCodes = {
  LICENSING: 'licensing',
  RBAC: 'rbac',
  ADMIN_SANDBOXES: 'admin_sandboxes',
  STAGING_ENVIRONMENTS: 'staging_environments',
  SSO: 'sso',
  WHITELABEL: 'whitelabel',
  CREDIT_PRICING: 'credit_pricing',
  SCOPED_CREDIT: 'scoped_credit',
  BRANDED_EXPERIENCE: 'branded_experience',
  CPQ: 'cpq',
  MINIMUM_COMMITMENTS: 'minimum_commitments',
  OFFERS: 'offers',
  MULTIPLE_PHASES: 'multiple_phases',
  AI_MONETIZATION: 'ai_monetization',
  INVOICE_CONSOLIDATION: 'invoice_consolidation',
  INVOICE_ANNEXES: 'invoice_annexes',
  ROLLOUTS: 'rollouts',
  RETENTION: 'retention',
  CUSTOMER_SIGNALS: 'customer_signals',
  ACCOUNT_HIERARCHY: 'account_hierarchy',
  FINANCE_EXPORTS: 'finance_exports',
  PORTAL_SELF_SERVICE: 'portal_self_service',
} as const

/**
 * The features of the organization and tenant in the URL. The request names neither (the header
 * does), so they are part of the key: another tenant's answer is never served from the cache.
 */
export const useFeaturesQuery = () => {
  const transport = useTransport()
  const { organizationSlug, tenantSlug } = useTypedParams()
  const { queryKey } = createQueryOptions(getFeatures, {}, { transport })
  return useQuery({
    queryKey: [...queryKey, { organizationSlug, tenantSlug }],
    queryFn: ({ signal }) => callUnaryMethod(transport, getFeatures, {}, { signal }),
  })
}

/**
 * How the surface behind a gate renders: `open`, `locked` (shown as paid), or `hidden` (rendered
 * as if absent). Only a closed gate our catalog lists as unlisted hides; a code absent from the
 * answer, or no answer yet, is open with `fallback` and locked otherwise.
 */
export type GateState = 'open' | 'locked' | 'hidden'

export const gateState = (
  entitlements: FeatureEntitlement[] | undefined,
  code: string,
  fallback = false
): GateState => {
  const entry = entitlements?.find(e => e.code === code)
  if (entry === undefined) return fallback ? 'open' : 'locked'
  if (entry.enabled) return 'open'
  return entry.unlisted ? 'hidden' : 'locked'
}

/** UX-only, like every gate here: server-side checks remain authoritative. */
export const useGate = (code: string, options?: { default?: boolean }): GateState =>
  gateState(useFeaturesQuery().data?.entitlements, code, options?.default)

/** A surface any of several gates opens: open when one is, hidden when every one is. */
export const gatesState = (
  entitlements: FeatureEntitlement[] | undefined,
  codes: string[],
  fallback = false
): GateState => {
  const states = codes.map(code => gateState(entitlements, code, fallback))
  if (states.includes('open')) return 'open'
  return states.length > 0 && states.every(state => state === 'hidden') ? 'hidden' : 'locked'
}

export const useGates = (codes: string[], options?: { default?: boolean }): GateState =>
  gatesState(useFeaturesQuery().data?.entitlements, codes, options?.default)

/** The catalog product opening a gate, from the first of `codes` that names one. */
export const gateProduct = (
  entitlements: FeatureEntitlement[] | undefined,
  codes: string[]
): FeatureProduct | undefined => {
  for (const code of codes) {
    const product = entitlements?.find(e => e.code === code)?.product
    if (product) return product
  }
  return undefined
}

export const useGateProduct = (codes: string[]): FeatureProduct | undefined =>
  gateProduct(useFeaturesQuery().data?.entitlements, codes)

/** The features none of whose gates is open, leaving out the hidden ones. */
export const lockedFeatures = <T extends { gates: string[] }>(
  entitlements: FeatureEntitlement[] | undefined,
  features: T[]
): T[] => features.filter(feature => gatesState(entitlements, feature.gates) === 'locked')

/** Whether the gate is open; when the code is absent, `options.default` (default `false`). */
export const useEntitlement = (code: string, options?: { default?: boolean }): boolean =>
  useGate(code, options) === 'open'

/** Whether the gate's surfaces render at all, open or locked. */
export const useListed = (code: string): boolean => useGate(code) !== 'hidden'

export interface EntitlementLimit {
  enabled: boolean
  /** Unset when uncapped. */
  limit?: number
  /** Set when the server counts the usage. */
  remaining?: number
  /** Closed and unlisted: rendered as if absent. A reached limit is not closed. */
  hidden: boolean
  isLoading: boolean
}

/** Resolve a limit gate by code. UX-only, like `useEntitlement`. */
export const useEntitlementLimit = (code: string): EntitlementLimit => {
  const { data, isLoading } = useFeaturesQuery()
  const entry = data?.entitlements?.find(e => e.code === code)
  const decimal = (value?: string) => {
    const n = value === undefined ? NaN : Number(value)
    return Number.isFinite(n) ? n : undefined
  }
  return {
    enabled: entry?.enabled ?? false,
    limit: decimal(entry?.limit),
    remaining: decimal(entry?.remaining),
    hidden: gateState(data?.entitlements, code) === 'hidden',
    isLoading,
  }
}
