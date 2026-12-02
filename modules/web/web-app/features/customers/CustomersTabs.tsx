import { SlotSectionTabs } from '@/components/layouts'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { usePermissions } from '@/hooks/usePermissions'

import type { SectionTab } from '@/edition/types'

const useWalletsVisible = () => {
  const isExpress = useIsExpressOrganization()
  const { has } = usePermissions()
  return !isExpress && has('billing:invoices:read')
}

const TABS: SectionTab[] = [
  { label: 'Customers', path: 'customers' },
  { label: 'Wallets', path: 'customers/wallets', useVisible: useWalletsVisible },
]

/** Customers, Wallets, then the tabs modules add (`customers.tabs`), each its own page. */
export const CustomersTabs = () => <SlotSectionTabs name="customers.tabs" tabs={TABS} />
