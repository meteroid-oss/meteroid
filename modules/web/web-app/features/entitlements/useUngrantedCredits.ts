import { skipToken } from '@connectrpc/connect-query'

import { notGrantedLabel, ungrantedFeatures } from '@/features/entitlements/creditGrants'
import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { listEntitlementsByEntity } from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'

import type { Owner } from '@/features/entitlements/model'
import type { Price } from '@/rpc/api/prices/v1/models_pb'

/** The credit unit a credit charge grants, unset for any other price or credit in money. */
export const grantedCreditUnitOf = (prices: readonly Price[]): string | undefined => {
  for (const p of prices)
    if (p.pricing.case === 'creditPricing' && p.pricing.value.creditUnitId)
      return p.pricing.value.creditUnitId
  return undefined
}

/** "Not granted to Emails" for the credit charges of a plan version or add-on, by granted unit. */
export const useNotGrantedLabel = (owner: Owner | undefined) => {
  const listing = useQuery(
    listEntitlementsByEntity,
    owner && env.entitlementsEnabled ? { entity: { EntityId: owner } } : skipToken
  ).data
  return (prices: readonly Price[]) =>
    notGrantedLabel(ungrantedFeatures(listing, grantedCreditUnitOf(prices)))
}
