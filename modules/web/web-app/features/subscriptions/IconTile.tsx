import { cn } from '@md/ui'

import type { ReactNode } from 'react'

/**
 * An icon on a small grey tile, leading a row (the next invoice, a usage limit). Quiet on
 * purpose: the row's state is in its text and numbers, not in the icon. Give the row as much
 * space to the tile's left as above and below it, so the tile sits balanced in the box.
 */
export const IconTile = ({ children, className }: { children: ReactNode; className?: string }) => (
  <span
    aria-hidden
    className={cn(
      'flex size-8 shrink-0 items-center justify-center rounded-md border-[0.5px] border-foreground/10 bg-foreground/[0.05] text-muted-foreground [&_svg]:size-4',
      className
    )}
  >
    {children}
  </span>
)
