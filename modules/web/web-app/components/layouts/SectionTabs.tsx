import { BetaBadge, Tabs, TabsList, TabsTrigger } from '@md/ui'
import { Link, Navigate, useLocation } from 'react-router'

import { placeAfter, slotItems, useNavMainSections, useVisibleItems } from '@/edition'
import { useBasePath } from '@/hooks/useBasePath'
import { useFeaturesQuery } from '@/hooks/useEntitlement'
import { usePermissions } from '@/hooks/usePermissions'

import type { SectionTab } from '@/edition/types'

const alwaysVisible = () => true

/** The tab whose path the current page is on or under; of several, the longest path. */
export const activeSectionTab = (pathname: string, basePath: string, tabs: SectionTab[]) =>
  tabs
    .filter(tab => {
      const root = `${basePath}/${tab.path}`
      return pathname === root || pathname.startsWith(`${root}/`)
    })
    .sort((a, b) => b.path.length - a.path.length)[0]?.path

/** A section page's tabs in its header: each tab is its own route, the current one selected. */
export const SectionTabs = ({ tabs }: { tabs: SectionTab[] }) => {
  const basePath = useBasePath()
  const { pathname } = useLocation()
  const visible = useVisibleItems(
    tabs.map(tab => ({ ...tab, useVisible: tab.useVisible ?? alwaysVisible })),
    undefined
  )
  if (visible.length < 2) return null

  return (
    <Tabs value={activeSectionTab(pathname, basePath, visible) ?? ''}>
      <TabsList variant="ghost">
        {visible.map(tab => (
          <TabsTrigger key={tab.path} value={tab.path} asChild>
            <Link to={`${basePath}/${tab.path}`} className="gap-1.5">
              {tab.label}
              {tab.beta && <BetaBadge />}
              {tab.useCount && <TabCount useCount={tab.useCount} />}
            </Link>
          </TabsTrigger>
        ))}
      </TabsList>
    </Tabs>
  )
}

const TabCount = ({ useCount }: { useCount: () => number | undefined }) => {
  const count = useCount()
  if (!count) return null
  return (
    <span
      className="rounded-full bg-foreground/10 px-1.5 text-[10.5px] font-medium tabular-nums text-foreground"
      aria-label={`${count} waiting on you`}
    >
      {count > 99 ? '99+' : count}
    </span>
  )
}

/** Places each tab after the one its `after` names, also when that one is placed after another. */
export const placeChained = (own: SectionTab[], items: SectionTab[]) => {
  let placed = [...own, ...items.filter(tab => tab.after === undefined)]
  let pending = items.filter(tab => tab.after !== undefined)
  while (pending.length > 0) {
    const labels = new Set(placed.map(tab => tab.label))
    const ready = pending.filter(tab => labels.has(tab.after!))
    if (ready.length === 0) break
    placed = placeAfter(placed, ready, tab => tab.label)
    pending = pending.filter(tab => !ready.includes(tab))
  }
  return [...placed, ...pending]
}

/** The section's own tabs, then the ones modules give it, each after the tab its `after` names. */
export const SlotSectionTabs = ({
  name,
  tabs: own = [],
}: {
  name: SectionSlot
  tabs?: SectionTab[]
}) => {
  return <SectionTabs tabs={placeChained(own, slotItems(name))} />
}

type SectionSlot = 'analytics.tabs' | 'retention.tabs' | 'customers.tabs' | 'metrics.tabs'

/** A nav section's bare path: opens its first entry the caller sees, else its overview. */
export const SectionLanding = ({ section }: { section: string }) => {
  const basePath = useBasePath()
  const permissions = usePermissions()
  const features = useFeaturesQuery()
  const found = useNavMainSections().find(s => s.title === section)
  if (permissions.isLoading || features.isLoading) return null
  const entry = found?.items.find(
    item => !item.permission || [item.permission].flat().some(permissions.has)
  )
  const target = entry?.url ?? (found?.locked ? found.overview : undefined)
  return <Navigate to={target ? `${basePath}/${target}` : basePath} replace />
}
