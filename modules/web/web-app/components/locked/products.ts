import { EntitlementGrant } from '@/rpc/api/features/v1/features_pb'

import type { FeatureEntitlement, FeatureProduct } from '@/rpc/api/features/v1/features_pb'

export interface ProductFeature {
  name: string
  description?: string
}

/** A product of our catalog as the organization holds it: its switches missing and included,
 * and those announced as coming. */
export interface ProductOffer {
  product: FeatureProduct
  missing: ProductFeature[]
  included: ProductFeature[]
  coming: ProductFeature[]
}

/** Open here because the organization holds it, not because the tenant is a sandbox. */
export const isOwned = (entry: FeatureEntitlement) =>
  entry.enabled && entry.grantedBy !== EntitlementGrant.ENVIRONMENT

/**
 * Every product of our catalog by its switches with screens or controls (limits are upsold where
 * they are reached, API-only behaviour is not sold here): a missing one is closed, or open only by
 * the environment; an unlisted one shows only once held, an announced one as coming. Sorted by
 * product name.
 */
export const productOffers = (entitlements: FeatureEntitlement[] | undefined): ProductOffer[] => {
  const offers = new Map<string, ProductOffer>()
  for (const entry of entitlements ?? []) {
    if (!entry.product || entry.limit !== undefined || entry.properties.surface === 'api') continue
    const owned = isOwned(entry)
    const announced = entry.properties.visibility === 'announced'
    if (!owned && entry.unlisted && !announced) continue
    const offer = offers.get(entry.product.code) ?? {
      product: entry.product,
      missing: [],
      included: [],
      coming: [],
    }
    offers.set(entry.product.code, offer)
    const feature = { name: entry.name ?? entry.code, description: entry.description }
    const list = owned ? offer.included : announced ? offer.coming : offer.missing
    if (!list.some(f => f.name === feature.name)) list.push(feature)
  }
  return [...offers.values()]
    .map(offer => ({
      ...offer,
      included: offer.included.filter(f => !offer.missing.some(m => m.name === f.name)),
    }))
    .sort((a, b) => a.product.name.localeCompare(b.product.name))
}

/** The products the More panel lists: one of their switches is missing. */
export const missingProducts = (entitlements: FeatureEntitlement[] | undefined): ProductOffer[] =>
  productOffers(entitlements).filter(offer => offer.missing.length > 0)
