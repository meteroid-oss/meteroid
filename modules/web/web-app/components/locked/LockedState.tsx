import { cn } from '@md/ui'
import { LockIcon } from 'lucide-react'
import { ReactNode } from 'react'

import { PanelEmptyState } from '@/components/empty-state/PanelEmptyState'
import { TenantPageLayout } from '@/components/layouts'
import { DetailPageSurface } from '@/components/layouts/DetailLayout'
import { NotFound } from '@/features/NotFound'
import { CONTAINER } from '@/features/pricing/lines/editorStyles'
import { useFeaturesQuery, useGateProduct, useGates } from '@/hooks/useEntitlement'

import { ProductPitch } from './ProductPage'
import { RequestTrialButton } from './RequestTrialButton'

/**
 * A closed surface in its page's content area: its product's showcase where our catalog names one,
 * else (a license) the product's name and how to get it. `compact` keeps the short form, e.g. over
 * a blurred preview.
 */
export const LockedState = ({
  gates,
  label,
  className,
  compact,
}: {
  /** Any one opens the surface; the first naming a product names it here. */
  gates: string[]
  /** Shown where the catalog names no product (a license). */
  label: string
  className?: string
  compact?: boolean
}) => {
  const product = useGateProduct(gates)
  if (product && !compact)
    return (
      <div className={cn('w-full', className)}>
        <ProductPitch productCode={product.code} />
      </div>
    )
  return (
    <div className={cn(CONTAINER, className)}>
      <PanelEmptyState
        icon={LockIcon}
        title={product?.name ?? label}
        action={<RequestTrialButton product={product} features={gates} />}
      />
    </div>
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
  const state = useGates(gates, { upsell: true })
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
  const state = useGates(gates, { upsell: true })
  if (isLoading) return null
  if (state === 'hidden') return <NotFound />
  if (state === 'open') return <>{children}</>
  return <LockedPage gates={gates} label={label} header={header} />
}

/** A page's header over the locked state, on the detail pages' surface. */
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
      <DetailPageSurface>
        <div className="mx-auto w-full max-w-[1170px] px-6 pb-12 pt-10">
          <LockedState gates={gates} label={label} />
        </div>
      </DetailPageSurface>
    </div>
  </TenantPageLayout>
)
