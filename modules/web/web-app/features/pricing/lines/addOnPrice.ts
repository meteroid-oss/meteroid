import { formDataToPrice } from '@/features/pricing'

import type { AddOnPriceOverride } from '@/pages/tenants/subscription/create/state'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { Price } from '@/rpc/api/prices/v1/models_pb'
import type { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

/** An add-on as a deal holds it: how many, its seats, its own price or another cadence. */
export interface AddOnSelection {
  addOnId: string
  quantity?: number
  /** The cadence of another of its prices (not with `priceOverride`), the seats of a seat add-on. */
  parameterization?: { billingPeriod?: BillingPeriod; initialSlotCount?: number }
  priceOverride?: AddOnPriceOverride
}

export const addOnParameterization = (
  billingPeriod?: BillingPeriod,
  initialSlotCount?: number
): AddOnSelection['parameterization'] =>
  billingPeriod === undefined && initialSlotCount === undefined
    ? undefined
    : {
        ...(billingPeriod !== undefined && { billingPeriod }),
        ...(initialSlotCount !== undefined && { initialSlotCount }),
      }

const inCurrency = (addOn: Pick<AddOn, 'price' | 'prices'>, currency: string): Price[] => {
  const all = addOn.prices.length ? addOn.prices : addOn.price ? [addOn.price] : []
  return all.filter(p => !p.archivedAt && p.currency.toUpperCase() === currency.toUpperCase())
}

/**
 * The add-on's catalog price a deal in `currency` on `cadence` buys, as the server picks it
 * (`AddOn::in_currency`): the one on that cadence, else its first in the currency; its first price
 * when it has none there (older add-ons kept one).
 */
export const addOnPriceIn = (
  addOn: Pick<AddOn, 'price' | 'prices'>,
  currency: string,
  cadence?: BillingPeriod
): Price | undefined => {
  const prices = inCurrency(addOn, currency)
  return (
    (cadence !== undefined ? prices.find(p => p.cadence === cadence) : undefined) ??
    prices[0] ??
    addOn.price
  )
}

/** The add-on's other prices in the currency: other cadences a deal may buy it on. */
export const addOnOtherPrices = (
  addOn: Pick<AddOn, 'price' | 'prices'>,
  currency: string,
  shown: Price | undefined
): Price[] => inCurrency(addOn, currency).filter(p => p.id !== shown?.id)

/** What a selected add-on bills: its own price, else its catalog price on the cadence chosen. */
export const addOnBilledPrice = (
  addOn: Pick<AddOn, 'price' | 'prices'>,
  selection: Pick<AddOnSelection, 'parameterization' | 'priceOverride'>,
  currency: string,
  cadence?: BillingPeriod
): Price | undefined => {
  if (selection.priceOverride) {
    try {
      return formDataToPrice(
        selection.priceOverride.feeType,
        selection.priceOverride.formData,
        currency
      )
    } catch {
      return undefined
    }
  }
  return addOnPriceIn(addOn, currency, selection.parameterization?.billingPeriod ?? cadence)
}
