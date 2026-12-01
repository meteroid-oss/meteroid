import { useEffect } from 'react'
import { useSearchParams } from 'react-router'

import { useFeaturesQuery } from '@/hooks/useEntitlement'
import { useTenant } from '@/hooks/useTenant'
import { useQuery } from '@/lib/connectrpc'
import { getCurrentOrganizations } from '@/rpc/api/organizations/v1/organizations-OrganizationsService_connectquery'

import type { HelpTopicContext } from '@/edition/types'

/** The help page opened from "Request a trial": the request, pre-filled with the product. */
export const TrialRequest = ({ prefill }: HelpTopicContext) => {
  const [params] = useSearchParams()
  const features = useFeaturesQuery()
  const { tenant } = useTenant()
  const organization = useQuery(getCurrentOrganizations).data?.organization
  const code = params.get('product')
  const product = code
    ? features.data?.entitlements.find(e => e.product?.code === code)?.product
    : undefined
  const title = product ? `Request a trial of ${product.name}` : 'Request a trial'
  const request = `Please start a trial${product ? ` of ${product.name}` : ''} for ${organization?.tradeName ?? 'our organization'}${tenant ? ` (tenant ${tenant.name})` : ''}.`

  useEffect(() => {
    if (organization && !features.isLoading) prefill(request)
  }, [organization, features.isLoading, request, prefill])

  return (
    <div className="flex items-center justify-between gap-3 rounded-lg border border-brand/40 bg-brand/5 p-4 text-sm">
      <span className="font-medium text-foreground">{title}</span>
      <a
        className="text-xs text-muted-foreground underline hover:text-foreground"
        href={`mailto:team@meteroid.com?subject=${encodeURIComponent(title)}&body=${encodeURIComponent(request)}`}
      >
        Email us
      </a>
    </div>
  )
}
