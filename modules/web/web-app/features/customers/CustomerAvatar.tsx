import { cn } from '@md/ui'

/** The first letters of a customer's first two words: "Northwind Collective" → "NC". */
export const customerInitials = (name: string) =>
  name
    .split(/\s+/)
    .filter(word => /^[\p{L}\p{N}]/u.test(word))
    .slice(0, 2)
    .map(word => word[0]?.toUpperCase())
    .join('')

const SIZES = {
  // A list row's or a select's customer: 16px, one letter, a quiet square (the look the lists'
  // InitialAvatar had).
  xs: 'size-4 rounded-[3px] text-[9px]',
  // Home's top customers.
  sm: 'size-6 rounded-[5px] text-[10px]',
  // The customer page's title.
  lg: 'size-14 rounded-xl text-lg',
}

// The 16px square stands off the table card on its own fill, without the larger tiles' edge.
const XS_LOOK =
  'bg-accent text-faint-foreground dark:bg-[hsl(0_0%_23.5%)] dark:text-[hsl(0_0%_56%)] uppercase'
const TILE_LOOK = 'border border-border bg-foreground/[0.05] font-display text-foreground/80'

/**
 * A customer's initials in a neutral tile, the same wherever a customer is shown: `xs` in list
 * rows and selects (one letter), `sm` on Home, `lg` on the customer page.
 */
export const CustomerAvatar = ({
  name,
  size = 'sm',
  className,
}: {
  name: string
  size?: keyof typeof SIZES
  className?: string
}) => (
  <div
    aria-hidden
    // A row's name underlines on hover, its avatar not (`mt-row-primary` in main.css).
    data-avatar
    className={cn(
      'flex shrink-0 items-center justify-center font-medium leading-none',
      size === 'xs' ? XS_LOOK : TILE_LOOK,
      SIZES[size],
      className
    )}
  >
    {(size === 'xs' ? name.trim().charAt(0).toUpperCase() : customerInitials(name)) || '?'}
  </div>
)
