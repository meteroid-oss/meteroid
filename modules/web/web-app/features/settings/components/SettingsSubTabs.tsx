import { Tabs, TabsContent, TabsList, TabsTrigger } from '@md/ui'
import { LockIcon } from 'lucide-react'

import { useQueryState } from '@/hooks/useQueryState'

import type { SettingsSubTab } from '@/edition/types'

export interface VisibleSubTab {
  tab: SettingsSubTab
  locked: boolean
}

/** Calls each tab's hooks in turn: pass the same list, in the same order, on every render. */
export const useVisibleSubTabs = (tabs: SettingsSubTab[]): VisibleSubTab[] =>
  tabs
    .map(tab => ({ tab, show: tab.useVisible(), locked: tab.useLocked?.() ?? false }))
    .filter(t => t.show)
    .map(({ tab, locked }) => ({ tab, locked }))

/** Sorted by `order`. */
export const bySubTabOrder = (a: SettingsSubTab, b: SettingsSubTab) => a.order - b.order

/**
 * A settings tab's own tabs, the chosen one kept in the URL as `param`. A single tab shows
 * without a tab bar.
 */
export const SettingsSubTabs = ({ param, tabs }: { param: string; tabs: VisibleSubTab[] }) => {
  const [sub, setSub] = useQueryState(param, tabs[0]?.tab.value ?? '')
  const active = tabs.find(t => t.tab.value === sub) ?? tabs[0]

  if (tabs.length === 1) {
    const Only = tabs[0].tab.Content
    return <Only />
  }

  return (
    <Tabs value={active?.tab.value} onValueChange={setSub} className="flex flex-col gap-5">
      <TabsList variant="underline" className="w-full">
        {tabs.map(({ tab, locked }) => (
          <TabsTrigger key={tab.value} value={tab.value}>
            {tab.label}
            {locked && <LockIcon size={12} className="text-warning" />}
          </TabsTrigger>
        ))}
      </TabsList>
      {tabs.map(({ tab }) => (
        <TabsContent key={tab.value} value={tab.value} className="mt-0">
          <tab.Content />
        </TabsContent>
      ))}
    </Tabs>
  )
}
