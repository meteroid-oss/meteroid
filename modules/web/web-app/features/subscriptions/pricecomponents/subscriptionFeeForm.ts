import { create } from '@bufbuild/protobuf'

import { protoPricingToFormData } from '@/features/pricing'
import {
  FeeStructure_BillingType,
  OneTimePricingSchema,
  SlotPricingSchema,
  UsagePricingSchema,
} from '@/rpc/api/prices/v1/models_pb'
import { SubscriptionFeeBillingPeriod } from '@/rpc/api/subscriptions/v1/models_pb'

import type { ChargeBodyContext } from '@/features/plans/charges/InlineChargeFields'
import type { ChargeLock } from '@/features/plans/charges/compile'
import type { ComponentFeeType } from '@/features/pricing'
import type { OneTimePricing } from '@/rpc/api/prices/v1/models_pb'
import type { SubscriptionFee } from '@/rpc/api/subscriptions/v1/models_pb'

// A live fee read as the plan editor's price form holds it: what an amendment or a phase prices
// starts from the fee as billed today.

/**
 * Map a live SubscriptionFee oneof to the ComponentFeeType used by the pricing
 * forms. The proto's `recurring` case corresponds to the `extraRecurring` fee type.
 */
export const feeTypeFromSubscriptionFee = (fee?: SubscriptionFee): ComponentFeeType => {
  switch (fee?.fee.case) {
    case 'rate':
      return 'rate'
    case 'oneTime':
      return 'oneTime'
    case 'recurring':
      return 'extraRecurring'
    case 'capacity':
      return 'capacity'
    case 'slot':
      return 'slot'
    case 'usage':
      return 'usage'
    case 'credit':
      return 'credit'
    default:
      return 'rate'
  }
}

const usageModelProtoToForm: Record<string, string> = {
  perUnit: 'per_unit',
  tiered: 'tiered',
  volume: 'volume',
  package: 'package',
  dimensionRates: 'dimension_rates',
  // Read by the server as rates by dimension; kept for data cached before.
  matrix: 'dimension_rates',
  rateCard: 'rate_card',
  percentage: 'percentage',
  dynamic: 'dynamic',
}

export const periodToCadence = (
  period: SubscriptionFeeBillingPeriod
): 'MONTHLY' | 'QUARTERLY' | 'SEMIANNUAL' | 'ANNUAL' => {
  switch (period) {
    case SubscriptionFeeBillingPeriod.QUARTERLY:
      return 'QUARTERLY'
    case SubscriptionFeeBillingPeriod.SEMIANNUAL:
      return 'SEMIANNUAL'
    case SubscriptionFeeBillingPeriod.YEARLY:
      return 'ANNUAL'
    default:
      return 'MONTHLY'
  }
}

/** What a live fee lets its custom price be (its own kind), and its metric or seat label. */
export const feeCharge = (
  fee?: SubscriptionFee
): { lock: ChargeLock; product: ChargeBodyContext } => {
  const lock: ChargeLock = { feeType: feeTypeFromSubscriptionFee(fee) }
  switch (fee?.fee.case) {
    case 'capacity':
    case 'usage':
      return { lock, product: { metricId: fee.fee.value.metricId } }
    case 'slot':
      return { lock, product: { slotUnitName: fee.fee.value.unit } }
    case 'recurring':
      return {
        lock: {
          ...lock,
          billingType:
            fee.fee.value.billingType === FeeStructure_BillingType.ADVANCE ? 'ADVANCE' : 'ARREAR',
        },
        product: {},
      }
    default:
      return { lock, product: {} }
  }
}

/** A fixed quantity's price, its model kept: "3 × $10", or 3 units on tiers. */
const fixedQuantityFormData = (value: {
  rate: string
  quantity: number
  model?: OneTimePricing['model']
}) =>
  protoPricingToFormData({
    case: 'oneTimePricing',
    value: create(OneTimePricingSchema, {
      unitPrice: value.rate,
      quantity: value.quantity,
      model: value.model,
    }),
  })?.data ?? { unitPrice: value.rate, quantity: value.quantity }

/** Seed an override price form from a live fee, so its current prices show. */
export const subscriptionFeeToFormData = (
  fee: SubscriptionFee | undefined,
  period: SubscriptionFeeBillingPeriod
): Record<string, unknown> | undefined => {
  const f = fee?.fee
  const term = periodToCadence(period)
  switch (f?.case) {
    case 'rate':
      return { term, rate: f.value.rate }
    case 'oneTime':
      return fixedQuantityFormData(f.value)
    case 'recurring':
      return {
        term,
        billingType:
          f.value.billingType === FeeStructure_BillingType.ADVANCE ? 'ADVANCE' : 'ARREAR',
        ...fixedQuantityFormData(f.value),
      }
    case 'capacity':
      return {
        term,
        rate: f.value.rate,
        included: Number(f.value.included),
        overageRate: f.value.overageRate,
        creditUnitId: fee?.creditUnit?.creditUnitId ?? '',
        creditUnitRate: fee?.creditUnit?.rate ?? '',
      }
    case 'slot':
      return {
        term,
        slotUnitName: f.value.unit,
        quantityId: f.value.quantityId,
        unitRate: f.value.unitRate,
        minSlots: f.value.minSlots,
        maxSlots: f.value.maxSlots,
        // Seats priced by tiers or packages: the model's fields and `seatModel`.
        ...protoPricingToFormData({
          case: 'slotPricing',
          value: create(SlotPricingSchema, {
            unitRate: f.value.unitRate,
            minSlots: f.value.minSlots,
            maxSlots: f.value.maxSlots,
            model: f.value.model,
          }),
        })?.data,
        minimumCount: f.value.minSlots ?? 1,
        // Each policy enum currently has a single variant.
        upgradePolicy: 'PRORATED',
        downgradePolicy: 'REMOVE_AT_END_OF_PERIOD',
      }
    case 'usage': {
      const model = f.value.model
      const usageModel = usageModelProtoToForm[model.case ?? ''] ?? 'per_unit'
      const pricing = protoPricingToFormData({
        case: 'usagePricing',
        value: create(UsagePricingSchema, { model }),
      })
      return {
        metricId: f.value.metricId,
        usageModel,
        term,
        creditUnitId: fee?.creditUnit?.creditUnitId ?? '',
        creditUnitRate: fee?.creditUnit?.rate ?? '',
        ...pricing?.data,
      }
    }
    default:
      return undefined
  }
}
