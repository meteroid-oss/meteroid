import { GRANT_SOURCE_LABELS } from '@/features/offers/grants'
import { SubscriptionGrant_Source, SubscriptionGrant_Status } from '@/rpc/api/offers/v1/offers_pb'

import type { SubscriptionGrant } from '@/rpc/api/offers/v1/offers_pb'

type Sourced = Pick<SubscriptionGrant, 'source' | 'couponCode' | 'offerName'>

export interface GrantSource {
  label: string
  code?: string
  offerName?: string
}

export const grantSource = (grant: Sourced): GrantSource => ({
  label: GRANT_SOURCE_LABELS[grant.source],
  code:
    grant.source === SubscriptionGrant_Source.COUPON ? grant.couponCode || undefined : undefined,
  offerName: grant.offerName || undefined,
})

/** "Coupon LAUNCH50 · Launch", "Plan · Launch". */
export const grantSourceText = (grant: Sourced) => {
  const { label, code, offerName } = grantSource(grant)
  return [code ? `${label} ${code}` : label, offerName].filter(Boolean).join(' · ')
}

/** A grant still running or to start, that wrote something (R-185). */
export const canEndGrant = (grant: Pick<SubscriptionGrant, 'status' | 'refs'>) =>
  (grant.status === SubscriptionGrant_Status.SCHEDULED ||
    grant.status === SubscriptionGrant_Status.ACTIVE) &&
  grant.refs.length > 0
