import { InfoIcon } from 'lucide-react'
import * as React from 'react'

import { cn } from '@ui/lib'

import { Tooltip, TooltipContent, TooltipTrigger } from './tooltip'

/** An (i) next to a label or heading that shows `children` on hover or focus, e.g. as `labelTooltip`. */
export const Hint = ({
  children,
  label = 'More information',
  className,
}: {
  children: React.ReactNode
  label?: string
  className?: string
}) => (
  <Tooltip>
    <TooltipTrigger asChild>
      <button
        type="button"
        aria-label={label}
        className={cn(
          'inline-flex cursor-help text-muted-foreground hover:text-foreground transition-colors',
          className
        )}
      >
        <InfoIcon className="h-3.5 w-3.5" />
      </button>
    </TooltipTrigger>
    <TooltipContent multiline className="max-w-xs">
      {children}
    </TooltipContent>
  </Tooltip>
)
