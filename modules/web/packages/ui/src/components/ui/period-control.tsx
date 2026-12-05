import { cn } from '@ui/lib'

import { Tabs, TabsList, TabsTrigger } from './tabs'

/**
 * A report's period, as one field: preset ranges as the app's field tabs (7d · 30d · 90d · 12m)
 * and the dates they cover beside them, behind a hairline, in the field tabs' own frame. Home's
 * Overview uses it; Analytics can too.
 */
export const PeriodControl = <T extends string>({
  value,
  options,
  onChange,
  dates,
  label = 'Period',
  className,
}: {
  value: T
  options: readonly { value: T; label: string }[]
  onChange: (value: T) => void
  /** The days the range covers, shown after the tabs ("Nov 5 – Dec 4"); none while loading. */
  dates?: string
  /** Names the tabs for assistive technology. */
  label?: string
  className?: string
}) => (
  <div
    className={cn(
      'inline-flex h-8 max-w-full items-stretch rounded-md border-[0.5px] border-foreground/[0.14]',
      className
    )}
  >
    <Tabs value={value} onValueChange={next => next !== value && onChange(next as T)}>
      {/* The field tabs, their frame the control's: no edge of their own. */}
      <TabsList variant="field" aria-label={label} className="h-full border-0">
        {options.map(option => (
          <TabsTrigger key={option.value} value={option.value} className="tabular-nums">
            {option.label}
          </TabsTrigger>
        ))}
      </TabsList>
    </Tabs>
    {dates && (
      <span className="flex min-w-0 items-center truncate border-l-[0.5px] border-foreground/[0.14] px-2.5 text-xs tabular-nums text-foreground">
        {dates}
      </span>
    )}
  </div>
)
