import { KIND_TONES, shortWindowLabel, windowFromProto } from '@/features/offers/grants'
import { couponDiscountLabel } from '@/features/productCatalog/coupons/discountLabel'
import { Grant_Kind } from '@/rpc/api/offers/v1/offers_pb'

import type { GrantChip, GrantKind } from '@/features/offers/grants'
import type { QuoteCouponOffer, QuoteCouponTerms } from '@/rpc/api/quotes/v1/models_pb'

/** How long the discount lasts; a promotional credit and a code giving an offer have none. */
export const couponDurationLabel = (
  terms: Pick<QuoteCouponTerms, 'discount' | 'recurringValue' | 'durationMonths'>
): string | undefined => {
  if (!terms.discount || terms.discount.discountType.case === 'credit') return undefined
  const months = terms.durationMonths
  if (months) return `for ${months} ${months === 1 ? 'month' : 'months'}`
  const periods = terms.recurringValue
  if (periods === undefined) return 'forever'
  return periods === 1 ? 'once' : `first ${periods} billing periods`
}

/** "20% off · first 3 billing periods"; a code giving an offer, the offer's name. */
export const couponTermsLabel = (terms: QuoteCouponTerms) =>
  terms.discount
    ? [couponDiscountLabel(terms.discount), couponDurationLabel(terms)].filter(Boolean).join(' · ')
    : terms.offer?.offerName || 'Offer'

const GRANT_KINDS: Record<Grant_Kind, GrantKind> = {
  [Grant_Kind.DISCOUNT]: 'discount',
  [Grant_Kind.CREDIT]: 'credit',
  [Grant_Kind.ENTITLEMENT]: 'entitlement',
  [Grant_Kind.ADD_ON]: 'addOn',
}

/** "20% off · 3 months", "€25 credit · 30 d": what each grant gives as the document words it. */
export const documentGrantChips = (offer: Pick<QuoteCouponOffer, 'grants'>): GrantChip[] =>
  offer.grants.map((grant, index) => ({
    key: grant.grantId || `grant-${index}`,
    label: `${grant.label} · ${shortWindowLabel(windowFromProto(grant.window))}`,
    tone: KIND_TONES[GRANT_KINDS[grant.kind] ?? 'discount'],
  }))

/** The quote's own offer: its grants, then "Offer · Launch". */
export const documentOfferChips = (offer: QuoteCouponOffer): GrantChip[] => [
  ...documentGrantChips(offer),
  { key: 'offer', label: `Offer · ${offer.offerName}`, tone: 'info' },
]

/** The editor's coupon terms, a code giving an offer with the grants the server read for it. */
export const withServerCouponOffers = (
  terms: QuoteCouponTerms[],
  server: QuoteCouponTerms[] | undefined
): QuoteCouponTerms[] =>
  terms.map(term => {
    const offer = term.discount ? undefined : server?.find(s => s.code === term.code)?.offer
    return offer ? { ...term, offer } : term
  })
