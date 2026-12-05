import { Tabs, TabsList, TabsTrigger } from '@md/ui'
import { useNavigate } from 'react-router'

import { slotItems } from '@/edition'
import { useBasePath } from '@/hooks/useBasePath'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { listContractRenewals } from '@/rpc/api/renewals/v1/renewals-RenewalsService_connectquery'

export const RENEWALS_WINDOW_MAX = 365

/** The Renewals tab shows once a contract term renews or ends within a year. */
export const useRenewalsTabVisible = () => {
  const canRead = usePermissions().has('billing:subscriptions:read')
  const query = useQuery(
    listContractRenewals,
    { withinDays: RENEWALS_WINDOW_MAX },
    { enabled: canRead }
  )
  return canRead && (query.data?.renewals.length ?? 0) > 0
}

const noTab = () => undefined

/**
 * The subscription pages beside each other: the list; once contracts renew within a year,
 * Renewals; and an edition's page (Rollouts). Sibling pages only: the list's own segments (trials
 * ending, awaiting payment…) are views in its footer, not tabs.
 */
export const SubscriptionListTabs = ({ value }: { value: 'list' | 'renewals' | string }) => {
  const basePath = useBasePath()
  const navigate = useNavigate()
  const renewals = useRenewalsTabVisible()
  const useExtraTab = slotItems('subscriptionList.tab')[0]?.useTab ?? noTab
  const extra = useExtraTab()
  if (!renewals && !extra && value === 'list') return null

  return (
    <Tabs
      value={value}
      onValueChange={page =>
        navigate(
          extra && page === extra.value
            ? extra.path
            : `${basePath}/subscriptions${page === 'renewals' ? '/renewals' : ''}`
        )
      }
    >
      <TabsList variant="ghost">
        <TabsTrigger value="list">Subscriptions</TabsTrigger>
        {(renewals || value === 'renewals') && <TabsTrigger value="renewals">Renewals</TabsTrigger>}
        {extra && (
          <TabsTrigger value={extra.value}>
            {extra.label}
            {!!extra.count && (
              <span className="ml-1.5 tabular-nums text-muted-foreground">{extra.count}</span>
            )}
          </TabsTrigger>
        )}
      </TabsList>
    </Tabs>
  )
}
