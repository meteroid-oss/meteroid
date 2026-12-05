import { billsNothing } from '@/features/plans/storefront/planPrice'
import { byPosition } from '@/features/subscriptions/pricecomponents/planOption'

import type { PlanOverview } from '@/rpc/api/plans/v1/models_pb'
import type { SubscriptionDetails } from '@/rpc/api/subscriptions/v1/models_pb'

/** The currency target plans are offered in: the subscription's; a provisional one's customer's,
 * unset when the customer has none: any plan, priced as a new subscription to it (ADR-0028). */
export const offerCurrencyOf = (
  details: Pick<SubscriptionDetails, 'subscription' | 'planChangeCurrency'>
) =>
  details.subscription?.currencyProvisional
    ? details.planChangeCurrency
    : details.subscription?.currency

/** The options of `plan` sold in `currency`, any priced one when unset. A plan that bills
 * nothing sells every option in every currency (ADR-0028). */
export const soldOptionsOf = (plan: PlanOverview, currency: string | undefined) =>
  byPosition(plan.options).filter(
    o =>
      billsNothing(plan) ||
      plan.pricedOptions.some(
        p => p.optionId === o.id && (currency === undefined || p.currency === currency)
      )
  )

/** The currency the target's charges are read in: the server's for the target, else its own. */
export const targetCurrencyOf = (state: { targetCurrency?: string; currency: string }) =>
  state.targetCurrency || state.currency

/** The currency the change's amounts are in: the preview's, else the target's. */
export const changeCurrencyOf = (state: {
  preview?: { currency: string }
  targetCurrency?: string
  currency: string
}) => state.preview?.currency || targetCurrencyOf(state)
