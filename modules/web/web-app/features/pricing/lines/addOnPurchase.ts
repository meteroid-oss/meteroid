import { create } from '@bufbuild/protobuf'

import {
  buildPriceInputs,
  toPricingTypeFromFeeType,
  wrapAsNewPriceEntries,
} from '@/features/pricing'
import { CreateSubscriptionAddOnSchema } from '@/rpc/api/subscriptions/v1/models_pb'

import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { CreateSubscriptionAddOn } from '@/rpc/api/subscriptions/v1/models_pb'

type Purchase = Omit<AddOnSelection, 'parameterization'> & {
  parameterization?: AddOnSelection['parameterization'] & { committedCapacity?: bigint }
}

/**
 * An add-on as a subscription or a quote buys it: at its own price (with its seats), on another
 * of its prices, or as listed.
 */
export const addOnPurchase = (a: Purchase, currency: string): CreateSubscriptionAddOn => {
  const quantity = a.quantity ?? 1
  const { billingPeriod, initialSlotCount, committedCapacity } = a.parameterization ?? {}
  const override = a.priceOverride
  if (override) {
    const pricingType = toPricingTypeFromFeeType(
      override.feeType,
      override.feeType === 'usage' ? (override.formData.usageModel as string) : undefined
    )
    const counted = initialSlotCount !== undefined || committedCapacity !== undefined
    return create(CreateSubscriptionAddOnSchema, {
      addOnId: a.addOnId,
      quantity,
      customization: {
        case: 'priceOverride',
        value: {
          name: override.name,
          priceEntry: wrapAsNewPriceEntries(
            buildPriceInputs(pricingType, override.formData, currency)
          )[0],
          parameters: counted ? { initialSlotCount, committedCapacity } : undefined,
        },
      },
    })
  }
  const parameterized =
    billingPeriod !== undefined || initialSlotCount !== undefined || committedCapacity !== undefined
  return create(CreateSubscriptionAddOnSchema, {
    addOnId: a.addOnId,
    quantity,
    ...(parameterized && {
      customization: {
        case: 'parameterization' as const,
        value: { billingPeriod, initialSlotCount, committedCapacity },
      },
    }),
  })
}
