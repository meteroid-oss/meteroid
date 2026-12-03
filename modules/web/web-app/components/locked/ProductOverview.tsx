import { cn } from '@md/ui'
import { Check } from 'lucide-react'
import { useState } from 'react'

import { ListPageHeader, TenantPageLayout } from '@/components/layouts'
import { DetailPageSurface } from '@/components/layouts/DetailLayout'
import { slotItems } from '@/edition'
import { CONTAINER, SECTION_TITLE } from '@/features/pricing/lines/editorStyles'
import { gateProduct, lockedFeatures, useFeaturesQuery } from '@/hooks/useEntitlement'

import { RequestTrialButton } from './RequestTrialButton'

import type { ProductMedia } from '@/edition/types'
import type { FeatureEntitlement, FeatureProduct } from '@/rpc/api/features/v1/features_pb'

interface ShowcaseFeature {
  name: string
  description?: string
}

interface Showcase {
  product?: FeatureProduct
  features: ShowcaseFeature[]
}

/** A feature as our catalog names it, through the first of its gates the catalog describes. */
const described = (
  entitlements: FeatureEntitlement[] | undefined,
  feature: { label: string; gates: string[] }
): ShowcaseFeature => {
  const entry = feature.gates
    .map(code => entitlements?.find(e => e.code === code))
    .find(e => e?.name)
  return { name: entry?.name ?? feature.label, description: entry?.description }
}

/**
 * A nav section's overview (its "More" entry): one showcase per closed product, with the features
 * it opens and its media. Hidden features are left out; those naming no product (a license) share
 * one showcase.
 */
export const ProductOverview = ({ section }: { section: string }) => {
  const { data, isLoading } = useFeaturesQuery()
  const features = slotItems('layout.navMain')
    .filter(s => s.title === section)
    .flatMap(s => s.features ?? [])
  const media = slotItems('locked.productMedia')

  const showcases: Showcase[] = []
  for (const feature of lockedFeatures(data?.entitlements, features)) {
    const product = gateProduct(data?.entitlements, feature.gates)
    const entry = described(data?.entitlements, feature)
    const showcase = showcases.find(s => s.product?.code === product?.code)
    if (!showcase) showcases.push({ product, features: [entry] })
    else if (!showcase.features.some(f => f.name === entry.name)) showcase.features.push(entry)
  }
  // Those with media first, each across the page; the others side by side.
  const mediaOf = (showcase: Showcase) => media.filter(m => m.product === showcase.product?.code)
  const shown = showcases.filter(s => mediaOf(s).length > 0)
  const plain = showcases.filter(s => mediaOf(s).length === 0)

  return (
    <TenantPageLayout>
      <div data-full-bleed className="flex min-h-0 flex-1 flex-col">
        <ListPageHeader title={section} />
        <DetailPageSurface>
          {isLoading ? null : showcases.length === 0 ? (
            <p className="px-6 py-16 text-center text-[13px] text-muted-foreground">All included</p>
          ) : (
            <div className="mx-auto flex w-full max-w-[1170px] flex-col gap-6 px-6 pb-8 pt-8">
              {shown.map((showcase, i) => (
                <ProductShowcase
                  key={showcase.product?.code ?? ''}
                  showcase={showcase}
                  fallbackName={section}
                  media={mediaOf(showcase)}
                  mediaFirst={i % 2 === 1}
                />
              ))}
              {plain.length > 0 && (
                <div className="grid gap-6 md:grid-cols-2">
                  {plain.map(showcase => (
                    <ProductShowcase
                      key={showcase.product?.code ?? ''}
                      showcase={showcase}
                      fallbackName={section}
                      media={[]}
                      mediaFirst={false}
                    />
                  ))}
                </div>
              )}
            </div>
          )}
        </DetailPageSurface>
      </div>
    </TenantPageLayout>
  )
}

const ProductShowcase = ({
  showcase: { product, features },
  fallbackName,
  media,
  mediaFirst,
}: {
  showcase: Showcase
  fallbackName: string
  media: ProductMedia[]
  mediaFirst: boolean
}) => {
  // A product that is one feature lists none when the product's name or description says it.
  const repeats =
    features.length === 1 &&
    (features[0].name === product?.name ||
      (!!product?.description && features[0].description === product.description))
  const listed = repeats ? [] : features
  return (
    <section
      className={cn(
        CONTAINER,
        'grid overflow-hidden',
        media.length > 0 && 'lg:grid-cols-[minmax(0,5fr)_minmax(0,6fr)]'
      )}
    >
      <div
        className={cn(
          'flex flex-col gap-5 p-6 lg:p-8',
          media.length > 0 && mediaFirst && 'lg:order-2'
        )}
      >
        <div className="flex flex-col gap-1">
          <h2 className={SECTION_TITLE}>{product?.name ?? fallbackName}</h2>
          {product?.description && (
            <p className="text-[13px] leading-relaxed text-muted-foreground">
              {product.description}
            </p>
          )}
        </div>
        <ul className="grid gap-3.5">
          {listed.map(feature => (
            <li key={feature.name} className="flex gap-3">
              <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-full bg-tag-success-bg text-tag-success">
                <Check size={10} strokeWidth={3} />
              </span>
              <div className="flex min-w-0 flex-col gap-0.5">
                <span className="text-[13px] font-medium text-foreground">{feature.name}</span>
                {feature.description && (
                  <span className="text-xs leading-snug text-muted-foreground">
                    {feature.description}
                  </span>
                )}
              </div>
            </li>
          ))}
        </ul>
        <div className="mt-auto pt-2">
          <RequestTrialButton product={product} size="md" />
        </div>
      </div>
      {media.length > 0 && <MediaPanel media={media} />}
    </section>
  )
}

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
