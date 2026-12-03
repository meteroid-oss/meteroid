import { Slot } from '@radix-ui/react-slot'
import * as React from 'react'

import { cn } from '@ui/lib'

import { Tooltip, TooltipContent, TooltipTrigger } from './tooltip'

/**
 * A link inside running text or a table cell: a dotted underline at rest; on hover the underline
 * turns solid and a soft box lights up behind it. The box's padding is taken back by a negative
 * margin, so the text sits exactly where plain text would.
 */
export const inlineLinkClassName = cn(
  'relative -mx-1.5 -my-0.5 inline-block cursor-pointer rounded-[5px] px-1.5 py-0.5',
  'underline decoration-foreground/30 decoration-dotted decoration-1 underline-offset-[4px]',
  'transition-colors hover:bg-foreground/[0.07] hover:decoration-solid hover:decoration-foreground/60',
  'data-[state=open]:bg-foreground/[0.07] data-[state=open]:decoration-solid',
  'focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring',
  'disabled:pointer-events-none disabled:no-underline disabled:opacity-60'
)

export interface InlineLinkProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  /** Render the child (an `<a>`, a router `Link`) with the link's look instead of a button. */
  asChild?: boolean
  /** A short hint shown above it on hover. */
  tooltip?: React.ReactNode
}

export const InlineLink = React.forwardRef<HTMLButtonElement, InlineLinkProps>(
  ({ asChild = false, tooltip, className, type, ...props }, ref) => {
    const Comp = asChild ? Slot : 'button'
    const link = (
      <Comp
        ref={ref}
        type={asChild ? undefined : (type ?? 'button')}
        className={cn(inlineLinkClassName, className)}
        {...props}
      />
    )
    if (!tooltip) return link
    return (
      <Tooltip>
        <TooltipTrigger asChild>{link}</TooltipTrigger>
        <TooltipContent side="top">{tooltip}</TooltipContent>
      </Tooltip>
    )
  }
)
InlineLink.displayName = 'InlineLink'
