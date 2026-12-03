import { cn } from '@md/ui'
import { LockIcon } from 'lucide-react'

// Inline marker of a capability this organization does not have. Sits next to a disabled
// control or a section title: a neutral tag, as the deal editors' "Enterprise".
export const PlanLockChip = ({
  label = 'Enterprise',
  noLabel = false,
  className,
}: {
  label?: string
  noLabel?: boolean
  className?: string
}) => (
  <span
    className={cn(
      'inline-flex h-[18px] shrink-0 items-center gap-1 rounded-[4px] bg-tag-neutral-bg px-1.5 text-[11px] font-normal leading-none text-tag-neutral',
      className
    )}
  >
    <LockIcon size={10} />
    {!noLabel && label}
  </span>
)
