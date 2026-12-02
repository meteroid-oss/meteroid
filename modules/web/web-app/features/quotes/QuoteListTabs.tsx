import { Tabs, TabsList, TabsTrigger } from '@md/ui'
import { Link } from 'react-router'

import { slotItems, useVisibleItems } from '@/edition'
import { useBasePath } from '@/hooks/useBasePath'

const QUOTES = 'quotes'

const alwaysVisible = () => true

/** Quotes, then the tabs modules add (`quoteList.tabs`); nothing when none shows. */
export const QuoteListTabs = ({ active }: { active?: string }) => {
  const basePath = useBasePath()
  const tabs = useVisibleItems(
    slotItems('quoteList.tabs').map(tab => ({
      ...tab,
      useVisible: tab.useVisible ?? alwaysVisible,
    })),
    undefined
  )
  if (tabs.length === 0) return null

  return (
    <Tabs value={active ?? QUOTES}>
      <TabsList variant="ghost">
        <TabsTrigger value={QUOTES} asChild>
          <Link to={`${basePath}/quotes`}>Quotes</Link>
        </TabsTrigger>
        {tabs.map(tab => (
          <TabsTrigger key={tab.path} value={tab.path} asChild>
            <Link to={`${basePath}/quotes/${tab.path}`}>{tab.label}</Link>
          </TabsTrigger>
        ))}
      </TabsList>
    </Tabs>
  )
}
