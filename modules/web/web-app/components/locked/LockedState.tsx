import { LockIcon } from 'lucide-react'
import { ReactNode } from 'react'

import { SectionEmptyState } from '@/components/empty-state/SectionEmptyState'
import { TenantPageLayout } from '@/components/layouts'
import { NotFound } from '@/features/NotFound'
import { useFeaturesQuery, useGateProduct, useGates } from '@/hooks/useEntitlement'

import { RequestTrialButton } from './RequestTrialButton'

/** A closed surface in its page's content area: the product opening it, and how to get it. */
export const LockedState = ({
  gates,
  label,
  className,
}: {
  /** Any one opens the surface; the first naming a product names it here. */
  gates: string[]
  /** Shown where the catalog names no product (a license). */
  label: string
  className?: string
}) => {
  const product = useGateProduct(gates)
  return (
    <SectionEmptyState
      icon={<LockIcon />}
      action={<RequestTrialButton product={product} />}
      className={className ?? 'bg-card'}
    >
      <span className="font-medium text-foreground">{product?.name ?? label}</span>
    </SectionEmptyState>
  )
}

/**
 * Content behind gates, under a header its page renders: the content when a gate is open, the
 * locked state otherwise, the app's missing page when every gate is hidden. The content (and
 * its data) mounts only when open.
 */
export const GatedContent = ({
  gates,
  label,
  className,
  children,
}: {
  gates: string[]
  label: string
  className?: string
  children: ReactNode
}) => {
  const { isLoading } = useFeaturesQuery()
  const state = useGates(gates)
  if (isLoading) return null
  if (state === 'hidden') return <NotFound />
  if (state === 'locked') return <LockedState gates={gates} label={label} className={className} />
  return <>{children}</>
}

/**
 * A route behind gates whose page renders its own frame: the page when a gate is open,
 * otherwise the page's `header` above the locked state, so its title and tabs stay.
 */
export const GatedPage = ({
  gates,
  label,
  header,
  children,
}: {
  gates: string[]
  label: string
  header: ReactNode
  children: ReactNode
}) => {
  const { isLoading } = useFeaturesQuery()
  const state = useGates(gates)
  if (isLoading) return null
  if (state === 'hidden') return <NotFound />
  if (state === 'open') return <>{children}</>
  return <LockedPage gates={gates} label={label} header={header} />
}

/** A page's header over the locked state, in the list pages' frame. */
export const LockedPage = ({
  gates,
  label,
  header,
}: {
  gates: string[]
  label: string
  header: ReactNode
}) => (
  <TenantPageLayout>
    <div data-full-bleed className="flex min-h-0 flex-1 flex-col">
      {header}
      <div className="px-6 pb-10 pt-6">
        <LockedState gates={gates} label={label} />
      </div>
    </div>
  </TenantPageLayout>
)
