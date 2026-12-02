import { Tabs, TabsList, TabsTrigger } from '@md/ui'
import { useNavigate } from 'react-router'

import { TRIAL_VIEWS } from '@/features/subscriptions/trial/trialList'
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

/** The subscription list's views: all, the trial views, then the contract renewals. */
export const SubscriptionListTabs = ({
  value,
  onTrialView,
  trialEndingLabel,
}: {
  value: string
  /** On the list itself, a trial view switches in place. */
  onTrialView?: (view: string) => void
  /** The "Trials ending" tab's label when the list shows another window than the default. */
  trialEndingLabel?: string
}) => {
  const basePath = useBasePath()
  const navigate = useNavigate()
  const renewals = useRenewalsTabVisible()

  const onValueChange = (view: string) => {
    if (view === 'renewals') navigate(`${basePath}/subscriptions/renewals`)
    else if (onTrialView) onTrialView(view)
    else navigate(`${basePath}/subscriptions${view === 'all' ? '' : `?trial=${view}`}`)
  }

  return (
    <Tabs value={value} onValueChange={onValueChange}>
      <TabsList variant="ghost">
        {TRIAL_VIEWS.map(view => (
          <TabsTrigger key={view.value} value={view.value}>
            {view.value === 'ending' && trialEndingLabel ? trialEndingLabel : view.label}
          </TabsTrigger>
        ))}
        {(renewals || value === 'renewals') && <TabsTrigger value="renewals">Renewals</TabsTrigger>}
      </TabsList>
    </Tabs>
  )
}
