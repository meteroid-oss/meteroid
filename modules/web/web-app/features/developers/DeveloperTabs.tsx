import { Navigate } from 'react-router'

import { placeAfter, slotItems, useVisibleItems } from '@/edition'
import { useBasePath } from '@/hooks/useBasePath'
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
    path: 'developers/events',
    useVisible: () => {
      const isExpress = useIsExpressOrganization()
      return useCanView('events:read') && !isExpress
    },
  },
  {
    label: 'Webhooks',
    path: 'developers/webhooks',
    useVisible: () => useCanView('developers:read'),
  },
  {
    label: 'API keys',
    path: 'developers/api-keys',
    useVisible: () => useCanView('developers:read'),
  },
]

const alwaysVisible = () => true

const developerTabs = () =>
  placeAfter(CORE_TABS, slotItems('developers.tabs'), tab => tab.label).map(tab => ({
    ...tab,
    useVisible: tab.useVisible ?? alwaysVisible,
  }))

export const DEVELOPERS_CRUMB = { label: 'Developers' }

/**
 * The Developers sections the caller may open, in order: the entries folding out under
 * Developers in the nav (the pages carry no tabs of their own).
 */
export const useDeveloperTabs = () => useVisibleItems(developerTabs(), undefined)

/** `developers`: the first section the caller may open. */
export const DevelopersLanding = () => {
  const basePath = useBasePath()
  const { isLoading } = usePermissions()
  const first = useDeveloperTabs()[0]
  if (isLoading) return null
  return <Navigate to={first ? `${basePath}/${first.path}` : basePath} replace />
}
