import { create } from '@bufbuild/protobuf'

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
import { mapDatev2 } from '@/lib/mapping'
import { offerRequest, trialRequest } from '@/pages/tenants/subscription/create/trial'
import {
  BankTransferSchema,
  ExternalSchema,
  OnlinePaymentSchema,
  PaymentMethodsConfigSchema,
} from '@/rpc/api/subscriptions/v1/models_pb'

import type {
  CreateSubscriptionState,
  PaymentMethodsConfigType,
} from '@/pages/tenants/subscription/create/state'
import type { PaymentMethodsConfig } from '@/rpc/api/subscriptions/v1/models_pb'

// Build PaymentMethodsConfig from state (simple: just the type, no overrides)
const buildProtoPaymentMethodsConfig = (
  type: PaymentMethodsConfigType
): PaymentMethodsConfig | undefined => {
  switch (type) {
    case 'online':
      // Online without config = inherit from invoicing entity
      return create(PaymentMethodsConfigSchema, {
        config: { case: 'online', value: create(OnlinePaymentSchema) },
      })
    case 'bankTransfer':
      return create(PaymentMethodsConfigSchema, {
        config: { case: 'bankTransfer', value: create(BankTransferSchema) },
      })
    case 'external':
      return create(PaymentMethodsConfigSchema, {
        config: { case: 'external', value: create(ExternalSchema) },
      })
    default:
      return undefined
  }
}

// Builds the CreateSubscription payload shared by the create call and the server-side
// preview (Subscription Summary), so the previewed first invoice matches what creation bills.
// Entitlements are resolved separately at create time and don't affect totals, so omitted here.
export const buildCreateSubscriptionMessage = (
  state: CreateSubscriptionState,
  currency: string,
  option: string | undefined
) => {
  // Map billingDay to billingDayAnchor
  // 'FIRST' = 1st of month (fixed day), 'SUB_START_DAY' = anniversary (undefined)
  const billingDayAnchor = state.billingDay === 'FIRST' ? 1 : state.billingDayAnchor

  return {
    planVersionId: state.planVersionId,
    customerId: state.customerId,
    option,
    startDate: mapDatev2(state.startDate),
    endDate: state.endDate && mapDatev2(state.endDate),
    billingDayAnchor,
    netTerms: state.netTerms,
    activationCondition: state.activationCondition,
    trial: trialRequest(state),
    offer: offerRequest(state),
    invoiceMemo: state.invoiceMemo,
    invoiceThreshold: state.invoiceThreshold,
    purchaseOrder: state.purchaseOrder,
    resourceId: state.resourceId,
    autoAdvanceInvoices: state.autoAdvanceInvoices,
    chargeAutomatically: state.chargeAutomatically,
    paymentMethodsConfig: buildProtoPaymentMethodsConfig(state.paymentMethodsType),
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
      addOns: state.addOns.map(a => ({
        addOnId: a.addOnId,
        quantity: a.quantity ?? 1,
        ...(a.priceOverride
          ? {
              customization: {
                case: 'priceOverride' as const,
                value: {
                  name: a.priceOverride.name,
                  priceEntry: wrapAsNewPriceEntries(
                    buildPriceInputs(
                      toPricingTypeFromFeeType(
                        a.priceOverride.feeType,
                        a.priceOverride.feeType === 'usage'
                          ? (a.priceOverride.formData.usageModel as string)
                          : undefined
                      ),
                      a.priceOverride.formData,
                      currency
                    )
                  )[0],
                },
              },
            }
          : a.parameterization && {
              customization: {
                case: 'parameterization' as const,
                value: {
                  initialSlotCount: a.parameterization.initialSlotCount,
                  billingPeriod: a.parameterization.billingPeriod,
                  committedCapacity: a.parameterization.committedCapacity,
                },
              },
            }),
      })),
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
