import { SlotSectionTabs } from '@/components/layouts'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { countOpenFeatureRequests } from '@/rpc/api/featurerequests/v1/featurerequests-FeatureRequestsService_connectquery'

import type { SectionTab } from '@/edition/types'

const useWalletsVisible = () => {
  const isExpress = useIsExpressOrganization()
  const { has } = usePermissions()
  return !isExpress && has('billing:invoices:read')
}

const useFeatureRequestsVisible = () => !useIsExpressOrganization() && env.entitlementsEnabled

const useOpenFeatureRequests = () => {
  const visible = useFeatureRequestsVisible()
  const query = useQuery(countOpenFeatureRequests, {}, { enabled: visible })
  return query.data ? Number(query.data.count) : undefined
}

const TABS: SectionTab[] = [
  { label: 'Customers', path: 'customers' },
  { label: 'Wallets', path: 'customers/wallets', useVisible: useWalletsVisible },
  {
    label: 'Feature requests',
    path: 'customers/feature-requests',
    useVisible: useFeatureRequestsVisible,
    useCount: useOpenFeatureRequests,
  },
]

/** The core tabs, then the ones modules add (`customers.tabs`), each its own page. */
export const CustomersTabs = () => <SlotSectionTabs name="customers.tabs" tabs={TABS} />
