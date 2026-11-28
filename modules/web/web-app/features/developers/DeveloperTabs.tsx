import { SectionTabs } from '@/components/layouts/SectionTabs'
import { placeAfter, slotItems, useVisibleItems } from '@/edition'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { usePermissions } from '@/hooks/usePermissions'

import type { SectionTab } from '@/edition/types'

// While permissions load, the tabs show, as the nav does.
const useCanView = (code: string) => {
  const { has, isLoading } = usePermissions()
  return isLoading || has(code)
}

const CORE_TABS: SectionTab[] = [
  {
    label: 'Events',
    path: 'events',
    useVisible: () => {
      const isExpress = useIsExpressOrganization()
      return useCanView('events:read') && !isExpress
    },
  },
  { label: 'Webhooks', path: 'developers/webhooks', useVisible: () => useCanView('settings:read') },
  { label: 'API keys', path: 'developers/api-keys', useVisible: () => useCanView('settings:read') },
]

const alwaysVisible = () => true

const developerTabs = () =>
  placeAfter(CORE_TABS, slotItems('developers.tabs'), tab => tab.label).map(tab => ({
    ...tab,
    useVisible: tab.useVisible ?? alwaysVisible,
  }))

export const DEVELOPERS_CRUMB = { label: 'Developers' }

/** The Developers tabs the caller may open, in order. */
export const useDeveloperTabs = () => useVisibleItems(developerTabs(), undefined)

/** The Developers pages' tabs, in their header. */
export const DeveloperTabs = () => <SectionTabs tabs={developerTabs()} />
