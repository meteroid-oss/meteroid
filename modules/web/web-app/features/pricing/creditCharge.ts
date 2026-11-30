import Decimal from 'decimal.js'

const isFree = (price: string) => {
  try {
    return new Decimal(price || 0).isZero()
  } catch {
    return false
  }
}

export const INCLUDED_CREDITS = 'Included credits'
export const CREDIT_PACK = 'Credit pack'

/** Included credits (free, every period or once) or a credit pack (sold). */
export const creditChargeLabel = (sold: boolean, once: boolean) =>
  sold ? CREDIT_PACK : once ? `${INCLUDED_CREDITS} · once` : INCLUDED_CREDITS

/** A credit charge by its price. */
export const creditChargeName = (price: string, once: boolean) =>
  creditChargeLabel(!isFree(price), once)

/** A credit charge by its price, where its cadence reads beside it. */
export const creditChargeKind = (price: string) => (isFree(price) ? INCLUDED_CREDITS : CREDIT_PACK)
