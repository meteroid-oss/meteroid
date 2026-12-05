import { useEffect } from 'react'
import { useSearchParams } from 'react-router'

import { RequestTrialInline, useRequestChannel } from '@/components/locked/RequestTrialForm'
import { useFeaturesQuery } from '@/hooks/useEntitlement'
import { useTenant } from '@/hooks/useTenant'
import { useQuery } from '@/lib/connectrpc'
import { getCurrentOrganizations } from '@/rpc/api/organizations/v1/organizations-OrganizationsService_connectquery'

import type { HelpTopicContext } from '@/edition/types'

/**
 * The help page opened from "Request a trial": the request itself where it can be sent from
 * here, else an email pre-filled with the product.
 */
export const TrialRequest = ({ prefill }: HelpTopicContext) => {
  const [params] = useSearchParams()
  const features = useFeaturesQuery()
  const channel = useRequestChannel()
  const code = params.get('product')
  const product = code
    ? features.data?.entitlements.find(e => e.product?.code === code)?.product
    : undefined
  const title = product ? `Request a trial of ${product.name}` : 'Request a trial'

  if (channel.loading || features.isLoading) return null
  if (channel.send && product) {
    return (
      <div className="flex flex-col gap-4 rounded-lg border border-brand/40 bg-brand/5 p-4 text-sm">
        <span className="font-medium text-foreground">{title}</span>
        <RequestTrialInline key={product.code} product={product} send={channel.send} />
      </div>
    )
  }
  return <TrialRequestEmail title={title} productName={product?.name} prefill={prefill} />
}

const TrialRequestEmail = ({
  title,
  productName,
  prefill,
}: HelpTopicContext & { title: string; productName?: string }) => {
  const { tenant } = useTenant()
  const organization = useQuery(getCurrentOrganizations).data?.organization
  const request = `Please start a trial${productName ? ` of ${productName}` : ''} for ${organization?.tradeName ?? 'our organization'}${tenant ? ` (tenant ${tenant.name})` : ''}.`

  useEffect(() => {
    if (organization) prefill(request)
  }, [organization, request, prefill])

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
