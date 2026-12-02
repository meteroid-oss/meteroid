import { skipToken } from '@connectrpc/connect-query'
import { useQueryClient } from '@tanstack/react-query'
import { useEffect } from 'react'

import { useQuery } from '@/lib/connectrpc'
import { useTypedParams } from '@/lib/utils/params'
import { activeTenant } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

export const useTenant = () => {
  const { tenantSlug } = useTypedParams()
  const queryClient = useQueryClient()

  const { data, isLoading, error, isRefetching } = useQuery(
    activeTenant,
    tenantSlug ? undefined : skipToken,
    {}
  )

  // Only a tenant loaded under another slug is stale: an unknown slug fails, and refetching
  // everything again would fail the same way, in a loop.
  useEffect(() => {
    if (tenantSlug && data?.tenant && data.tenant.slug !== tenantSlug) {
      queryClient.invalidateQueries()
    }
  }, [tenantSlug, data?.tenant?.slug])

  return { tenant: tenantSlug ? data?.tenant : undefined, isLoading, isRefetching, error }
}
