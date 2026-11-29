import { cn } from '@ui/lib'
import { forwardRef } from 'react'

import { chartTooltipClass } from '@/components/charts/chartTheme'

const CrosshairLine = forwardRef<HTMLDivElement, React.HTMLAttributes<HTMLDivElement>>(
  ({ className, ...props }, ref) => (
    <div
      ref={ref}
      className={cn(// A quiet guide: the line under the cursor, not a mark.
        'pointer-events-none absolute z-10 h-full w-px bg-foreground/20', className)}
      {...props}
    />
  )
)
CrosshairLine.displayName = 'CrosshairLine'

const CrosshairTooltip = forwardRef<HTMLDivElement, React.HTMLAttributes<HTMLDivElement>>(
  ({ className, ...props }, ref) => (
    <div
      ref={ref}
      className={cn(
        'absolute left-0 top-0 z-10',
        chartTooltipClass,
        className
      )}
      {...props}
    />
  )
)
CrosshairTooltip.displayName = 'CrosshairTooltip'

const CrosshairPoint = forwardRef<HTMLDivElement, React.HTMLAttributes<HTMLDivElement>>(
  ({ className, ...props }, ref) => (
    <div
      ref={ref}
      className={cn(
        // The hovered point: 8px, ringed in the surface so it reads over the line.
        'pointer-events-none absolute z-10 h-2 w-2 -translate-x-1/2 -translate-y-1/2 transform rounded-full bg-primary ring-2 ring-card',
        className
      )}
      {...props}
    />
  )
)
CrosshairPoint.displayName = 'CrosshairPoint'

export const Crosshair = {
  Line: CrosshairLine,
  Tooltip: CrosshairTooltip,
  Point: CrosshairPoint,
}
