import { createConnectQueryKey } from '@connectrpc/connect-query'
import { useQueryClient } from '@tanstack/react-query'
import { useCallback } from 'react'

import { listEntityActivity } from '@/rpc/api/activity/v1/activity-ActivityService_connectquery'
import {
  getEffectiveEntitlements,
  listEntitlementsByEntity,
} from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'
import {
  countOpenFeatureRequests,
  getFeatureRequest,
  getRequestDemand,
  listFeatureRequests,
} from '@/rpc/api/featurerequests/v1/featurerequests-FeatureRequestsService_connectquery'

import type { DescMethodUnary } from '@bufbuild/protobuf'

// The requests themselves, and what accepting one changes on the customer: overrides, activity.
const SCHEMAS: DescMethodUnary[] = [
  listFeatureRequests,
  getFeatureRequest,
  countOpenFeatureRequests,
  getRequestDemand,
  listEntitlementsByEntity,
  getEffectiveEntitlements,
  listEntityActivity,
]

export const useInvalidateFeatureRequests = () => {
  const queryClient = useQueryClient()
  return useCallback(
    () =>
      Promise.all(
        SCHEMAS.map(schema =>
          queryClient.invalidateQueries({
            queryKey: createConnectQueryKey({ schema, cardinality: undefined }),
          })
        )
      ),
    [queryClient]
  )
}
