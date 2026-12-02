import type { PurchaseLink } from '@/rpc/api/purchaselinks/v1/purchaselinks_pb'

/** What a link applies at purchase, as its select's value: none, an offer or a coupon. */
export const APPLIED_NONE = 'none'

const OFFER_PREFIX = 'offer:'
const COUPON_PREFIX = 'coupon:'

export const offerValue = (offerId: string) => `${OFFER_PREFIX}${offerId}`

export const couponValue = (code: string) => `${COUPON_PREFIX}${code}`

export const appliedValue = (link?: Pick<PurchaseLink, 'offerId' | 'couponCode'>): string => {
  if (link?.offerId) return offerValue(link.offerId)
  if (link?.couponCode) return couponValue(link.couponCode)
  return APPLIED_NONE
}

/** The request fields of a value: at most one of them set. */
export const appliedFields = (value: string): { offerId?: string; couponCode?: string } => {
  if (value.startsWith(OFFER_PREFIX)) return { offerId: value.slice(OFFER_PREFIX.length) }
  if (value.startsWith(COUPON_PREFIX)) return { couponCode: value.slice(COUPON_PREFIX.length) }
  return {}
}
