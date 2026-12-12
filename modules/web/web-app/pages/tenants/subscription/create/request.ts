import { serializeCustomProperties } from '@/features/customproperties/CustomPropertiesFields'
import {
  buildExistingProductRef,
  buildFeeStructure,
  buildNewProductRef,
  buildPriceInputs,
  existingPriceEntries,
  toPricingTypeFromFeeType,
  wrapAsNewPriceEntries,
} from '@/features/pricing'
import { addOnPurchase } from '@/features/pricing/lines/addOnPurchase'
import { paymentMethodsConfigOf } from '@/features/subscriptions/paymentMethods'
import { mapDatev2 } from '@/lib/mapping'
import { offerRequest, trialRequest } from '@/pages/tenants/subscription/create/trial'

import type { CreateSubscriptionState } from '@/pages/tenants/subscription/create/state'

// Builds the CreateSubscription payload shared by the create call and the server-side
// preview (Subscription Summary), so the previewed first invoice matches what creation bills.
// Entitlements are resolved separately at create time and don't affect totals, so omitted here.
export const buildCreateSubscriptionMessage = (
  state: CreateSubscriptionState,
  currency: string,
  option: string | undefined
) => {
  return {
    planVersionId: state.planVersionId,
    customerId: state.customerId,
    option,
    // The customer's, else the one chosen for a customer without one.
    currency,
    startDate: state.startsToday ? undefined : mapDatev2(state.startDate),
    endDate: state.endDate && mapDatev2(state.endDate),
    billingDayAnchor: state.billingDayAnchor,
    netTerms: state.netTerms,
    activationCondition: state.activationCondition,
    trial: trialRequest(state),
    offer: offerRequest(state),
    invoiceMemo: state.invoiceMemo,
    purchaseOrder: state.purchaseOrder,
    resourceId: state.resourceId,
    autoAdvanceInvoices: state.autoAdvanceInvoices,
    chargeAutomatically: state.chargeAutomatically,
    paymentMethodsConfig: paymentMethodsConfigOf(state),
    skipPastInvoices: state.skipPastInvoices,
    components: {
      parameterizedComponents: state.components.parameterized.map(c => ({
        componentId: c.componentId,
        initialSlotCount: c.initialSlotCount,
        committedCapacity: c.committedCapacity,
      })),
      overriddenComponents: state.components.overridden.map(c => {
        const pricingType = toPricingTypeFromFeeType(
          c.feeType,
          c.feeType === 'usage' ? (c.formData.usageModel as string) : undefined
        )
        const priceEntries = wrapAsNewPriceEntries(
          buildPriceInputs(pricingType, c.formData, currency)
        )
        return {
          componentId: c.componentId,
          name: c.name,
          // A price picked from the product's catalog is billed as it is.
          price: c.priceId ? existingPriceEntries([c.priceId])[0] : priceEntries[0],
        }
      }),
      extraComponents: state.components.extra.map(c => {
        const pricingType = toPricingTypeFromFeeType(
          c.feeType,
          c.feeType === 'usage' ? (c.formData.usageModel as string) : undefined
        )
        const priceEntries = wrapAsNewPriceEntries(
          buildPriceInputs(pricingType, c.formData, currency)
        )
        return {
          name: c.name,
          product: c.productId ? buildExistingProductRef(c.productId) : buildNewProductRef(c.name),
          price: c.priceId && c.productId ? existingPriceEntries([c.priceId])[0] : priceEntries[0],
          feeStructure: buildFeeStructure(c.feeType, c.formData),
        }
      }),
      removeComponents: state.components.removed,
    },
    addOns: {
      addOns: state.addOns.map(a => addOnPurchase(a, currency)),
    },
    coupons: {
      coupons: state.coupons.map(c => ({
        couponId: c.couponId,
      })),
    },
    minimumCommitmentOverride: state.minimumOverride,
    dropMinimumCommitment: !!state.dropMinimum,
    phases: state.phases ? { phases: state.phases } : undefined,
    term: state.term,
    customProperties: serializeCustomProperties(state.customProperties),
  }
}
