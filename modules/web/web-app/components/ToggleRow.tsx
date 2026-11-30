import { Label, Switch, cn } from '@md/ui'

import type { ReactNode } from 'react'

/**
 * A switch as Settings lays one out, as a row of a framed list (`framedList`): its name and what
 * it does on the left, the switch on the right.
 */
export const ToggleRow = ({
  id,
  label,
  description,
  checked,
  onCheckedChange,
  disabled,
  aside,
}: {
  id: string
  label: ReactNode
  description?: ReactNode
  checked: boolean
  onCheckedChange: (checked: boolean) => void
  disabled?: boolean
  /** Beside the name, e.g. the plan lock. */
  aside?: ReactNode
}) => (
  <div className="flex items-start justify-between gap-4 px-4 py-3">
    <div className="flex min-w-0 flex-col gap-0.5">
      <span className="flex items-center gap-2">
        <Label
          htmlFor={id}
          className={cn('text-sm text-foreground', disabled && 'text-muted-foreground')}
        >
          {label}
        </Label>
        {aside}
      </span>
      {description && <p className="text-[13px] text-muted-foreground">{description}</p>}
    </div>
    <Switch
      id={id}
      checked={checked}
      onCheckedChange={onCheckedChange}
      disabled={disabled}
      className="mt-0.5 shrink-0"
    />
  </div>
)
