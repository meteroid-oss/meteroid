import { skipToken } from '@connectrpc/connect-query'
import { Link } from 'react-router'

import { useBasePath } from '@/hooks/useBasePath'
import { useQuery } from '@/lib/connectrpc'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'

import type { Owner } from '@/features/entitlements/model'

/** The pricing of a plan version (its plan page, at the pricing) or of an add-on (its panel). */
export const pricingPath = (
  basePath: string,
  owner: Owner,
  plan?: { localId: string; version: number | 'draft' }
): string | undefined => {
  if (owner.case === 'addOnId') return `${basePath}/addons/${owner.value}`
  if (owner.case === 'planVersionId' && plan)
    return `${basePath}/plans/${plan.localId}/${plan.version}#pricing`
  return undefined
}

/** "Edit in pricing", where several charges or varying credits are changed. */
export const EditInPricingLink = ({
  owner,
  onNavigate,
  label = 'Edit in pricing',
}: {
  owner: Owner | undefined
  onNavigate?: () => void
  label?: string
}) => {
  const basePath = useBasePath()
  const versionId = owner?.case === 'planVersionId' ? owner.value : undefined
  const plan = useQuery(
    getPlanWithVersionByVersionId,
    versionId ? { localId: versionId } : skipToken
  ).data?.plan
  const to =
    owner &&
    pricingPath(
      basePath,
      owner,
      plan?.plan && plan.version
        ? {
            localId: plan.plan.localId,
            version: plan.version.isDraft ? 'draft' : plan.version.version,
          }
        : undefined
    )
  if (!to) return null
  return (
    <Link to={to} onClick={onNavigate} className="text-xs font-medium text-brand hover:underline">
      {label}
    </Link>
  )
}
