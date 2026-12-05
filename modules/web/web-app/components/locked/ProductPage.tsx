import { Badge, Button, cn } from '@md/ui'
import { Check, FlaskConical } from 'lucide-react'
import { useState } from 'react'
import { Link, useParams } from 'react-router'

import { ListPageHeader, TenantPageLayout } from '@/components/layouts'
import { DetailPageSurface } from '@/components/layouts/DetailLayout'
import { slotItems } from '@/edition'
import { NotFound } from '@/features/NotFound'
import { CONTAINER, SECTION_TITLE } from '@/features/pricing/lines/editorStyles'
import { useFeaturesQuery } from '@/hooks/useEntitlement'

import { RequestTrialButton } from './RequestTrialButton'
import { productOffers } from './products'
import { useSandboxPath } from './sandbox'

import type { ProductFeature, ProductOffer } from './products'
import type { ProductMedia } from '@/edition/types'

/** A product of our catalog (a "More" entry): what it adds, what the organization has of it. */
export const ProductPage = () => {
  const { productCode = '' } = useParams<{ productCode: string }>()
  const { data, isLoading } = useFeaturesQuery()
  if (isLoading) return null
  const offer = productOffers(data?.entitlements).find(o => o.product.code === productCode)
  if (!offer)
    return (
      <TenantPageLayout>
        <NotFound />
      </TenantPageLayout>
    )

  return (
    <TenantPageLayout>
      <div data-full-bleed className="flex min-h-0 flex-1 flex-col">
        <ListPageHeader title={offer.product.name} breadcrumbs={[{ label: 'More' }]} />
        <DetailPageSurface>
          <div className="mx-auto w-full max-w-[1170px] px-6 pb-8 pt-8">
            <ProductPitch productCode={productCode} />
          </div>
        </DetailPageSurface>
      </div>
    </TenantPageLayout>
  )
}

/** A product's showcase: on its page, and in place of a page or block it locks. */
export const ProductPitch = ({ productCode }: { productCode: string }) => {
  const { data } = useFeaturesQuery()
  const entry = slotItems('products').find(e => e.product === productCode)
  const sandboxPath = useSandboxPath(entry?.url)
  const offer = productOffers(data?.entitlements).find(o => o.product.code === productCode)
  if (!offer) return null
  const media = slotItems('locked.productMedia').filter(m => m.product === productCode)
  return (
    <ProductShowcase
      offer={offer}
      highlights={entry?.highlights ?? []}
      media={media}
      sandboxPath={sandboxPath}
    />
  )
}

const ProductShowcase = ({
  offer: { product, missing, included, coming },
  highlights,
  media,
  sandboxPath,
}: {
  offer: ProductOffer
  highlights: ProductFeature[]
  media: ProductMedia[]
  sandboxPath?: string
}) => {
  const held = missing.length === 0
  // A product that is one feature lists none when the product's name or description says it.
  const switches = [...included, ...missing]
  const repeats =
    switches.length === 1 &&
    (switches[0].name === product.name ||
      (!!product.description && switches[0].description === product.description))
  return (
    <section
      className={cn(
        CONTAINER,
        'grid overflow-hidden',
        media.length > 0 && 'lg:grid-cols-[minmax(0,5fr)_minmax(0,6fr)]'
      )}
    >
      <div className="flex flex-col gap-5 p-6 lg:p-8">
        <div className="flex flex-col gap-1">
          <h2 className={SECTION_TITLE}>{product.name}</h2>
          {product.description && (
            <p className="text-[13px] leading-relaxed text-muted-foreground">
              {product.description}
            </p>
          )}
        </div>
        <ul className="grid gap-3.5">
          {!repeats &&
            included.map(feature => (
              <FeatureRow key={feature.name} feature={feature} tag="Included" />
            ))}
          {!repeats &&
            missing.map(feature => <FeatureRow key={feature.name} feature={feature} />)}
          {highlights.map(feature => (
            <FeatureRow
              key={feature.name}
              feature={feature}
              tag={held ? 'Included' : undefined}
            />
          ))}
          {coming.map(feature => (
            <FeatureRow key={feature.name} feature={feature} tag="Soon" />
          ))}
        </ul>
        {!held && (
          <div className="mt-auto flex flex-wrap gap-2 pt-2">
            {sandboxPath && (
              <Button variant="outline" size="md" hasIcon asChild>
                <Link to={sandboxPath}>
                  <FlaskConical size={16} />
                  Try in sandbox
                </Link>
              </Button>
            )}
            <RequestTrialButton product={product} size="md" />
          </div>
        )}
      </div>
      {media.length > 0 && <MediaPanel media={media} />}
    </section>
  )
}

const FeatureRow = ({
  feature,
  tag,
}: {
  feature: ProductFeature
  tag?: 'Included' | 'Soon'
}) => (
  <li className="flex gap-3">
    <span
      className={cn(
        'mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-full',
        tag === 'Included'
          ? 'bg-tag-success-bg text-tag-success'
          : 'bg-tag-neutral-bg text-tag-neutral'
      )}
    >
      <Check size={10} strokeWidth={3} />
    </span>
    <div className="flex min-w-0 flex-col gap-0.5">
      <span className="flex items-center gap-2 text-[13px] font-medium text-foreground">
        {feature.name}
        {tag && (
          <Badge variant="secondary" size="sm">
            {tag}
          </Badge>
        )}
      </span>
      {feature.description && (
        <span className="text-xs leading-snug text-muted-foreground">{feature.description}</span>
      )}
    </div>
  </li>
)

/** The product's media, one at a time: a still or a muted loop, with a picker when several. */
const MediaPanel = ({ media }: { media: ProductMedia[] }) => {
  const [index, setIndex] = useState(0)
  const shown = media[Math.min(index, media.length - 1)]

  return (
    <div className="flex flex-col gap-3 border-t-[0.5px] border-foreground/[0.08] bg-inset p-4 lg:border-l-[0.5px] lg:border-t-0 lg:p-6">
      <div className="aspect-[16/10] overflow-hidden rounded-md border-[0.5px] border-foreground/13 bg-background shadow-sm">
        <MediaItem key={shown.src} media={shown} />
      </div>
      {media.length > 1 && (
        <div className="flex gap-2">
          {media.map((item, i) => (
            <button
              key={item.src}
              type="button"
              aria-label={item.alt}
              aria-pressed={item === shown}
              onClick={() => setIndex(i)}
              className={cn(
                'aspect-[16/10] w-20 overflow-hidden rounded-md border-[0.5px] transition-opacity',
                item === shown
                  ? 'border-foreground/40 opacity-100'
                  : 'border-foreground/13 opacity-60 hover:opacity-100'
              )}
            >
              <img
                src={item.poster ?? (item.kind === 'image' ? item.src : undefined)}
                alt=""
                className="size-full object-cover object-left-top"
              />
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

const MediaItem = ({ media }: { media: ProductMedia }) => {
  if (media.kind === 'image')
    return (
      <img src={media.src} alt={media.alt} className="size-full object-cover object-left-top" />
    )
  const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches
  return (
    <video
      src={media.src}
      poster={media.poster}
      aria-label={media.alt}
      autoPlay={!still}
      controls={still}
      muted
      loop
      playsInline
      className="size-full object-cover object-left-top"
    />
  )
}
