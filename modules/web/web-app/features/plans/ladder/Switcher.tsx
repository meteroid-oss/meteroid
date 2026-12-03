import { Tabs, TabsList, TabsTrigger, cn } from '@md/ui'
import { ReactNode } from 'react'

export interface SwitcherItem<T extends string> {
  value: T
  label: ReactNode
}

/** Field tabs (an option, a period): one tab stop, arrow keys move and select. */
export function Switcher<T extends string>({
  value,
  items,
  onChange,
  label,
  size = 'md',
  className,
}: {
  value: T | undefined
  items: SwitcherItem<T>[]
  onChange: (value: T) => void
  label: string
  size?: 'sm' | 'md'
  className?: string
}) {
  return (
    // Controlled even with nothing picked: '' matches no tab.
    <Tabs value={value ?? ''} onValueChange={next => onChange(next as T)}>
      <TabsList
        variant="field"
        aria-label={label}
        className={cn(size === 'sm' && 'h-7 [&>[role=tab]]:px-2 [&>[role=tab]]:text-xs', className)}
      >
        {items.map(item => (
          <TabsTrigger key={item.value} value={item.value}>
            {item.label}
          </TabsTrigger>
        ))}
      </TabsList>
    </Tabs>
  )
}
