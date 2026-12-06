import { useMemo } from 'react'

import { pricedCurrencies } from '@/features/plans/currencies/priceCells'
import {
  byPosition,
  inOption,
  newSubscriptionSale,
  optionHandle,
} from '@/features/subscriptions/pricecomponents/planOption'
import { useTenant } from '@/hooks/useTenant'
import { useQuery } from '@/lib/connectrpc'
import { getCustomerById } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { listPriceComponents } from '@/rpc/api/pricecomponents/v1/pricecomponents-PriceComponentsService_connectquery'

import type { UnsoldIn } from '@/features/subscriptions/pricecomponents/planOption'
import type { CreateSubscriptionState } from '@/pages/tenants/subscription/create/state'
import type { PlanOption } from '@/rpc/api/plans/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'

const NO_OPTIONS: PlanOption[] = []

export interface SubscriptionSale {
  options: PlanOption[]
  option?: PlanOption
  /** What `CreateSubscription.option` is sent: the option shown, so the server bills it. */
  handle?: string
  currency?: string
  /** The plan's charges as bought in the option, in the currency. */
  components?: PriceComponent[]
  /** Set when the customer's currency is one the plan is not sold in: it can't be subscribed. */
  unsold?: UnsoldIn
  /**
   * The customer has no currency and the plan bills: the currencies it is sold in, one to be
   * chosen (`currency` unset until then), which the customer adopts once billed.
   */
  choices?: string[]
}

/** The option and currency the new subscription is sold in, and its charges' prices there. */
export const useSubscriptionSale = ({
  planVersionId,
  customerId,
  option,
  currency: chosen,
  components,
  addOns,
}: {
  planVersionId?: string
  customerId?: string
  option?: string
  /** For a customer without a currency: the one chosen. */
  currency?: string
  /** The charges the subscription adds: on a plan that bills nothing, they decide its currency. */
  components?: Pick<CreateSubscriptionState['components'], 'extra' | 'overridden'>
  addOns?: unknown[]
}): SubscriptionSale => {
  const tenantCurrency = useTenant().tenant?.reportingCurrency
  const planQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: planVersionId ?? '' },
    { enabled: Boolean(planVersionId) }
  )
  const componentsQuery = useQuery(
    listPriceComponents,
    { planVersionId: planVersionId ?? '' },
    { enabled: Boolean(planVersionId) }
  )
  const customerQuery = useQuery(
    getCustomerById,
    { id: customerId ?? '' },
    { enabled: Boolean(customerId) }
  )

  const version = planQuery.data?.plan?.version
  const billsNothing = planQuery.data?.plan?.billsNothing === true
  const raw = componentsQuery.data?.components
  const customerCurrency = customerQuery.data?.customer?.currency
  const addsCharge =
    (addOns?.length ?? 0) > 0 ||
    (components?.extra.length ?? 0) > 0 ||
    (components?.overridden.length ?? 0) > 0

  return useMemo(() => {
    const options = version ? byPosition(version.options) : NO_OPTIONS
    if (!version || !raw) return { options }
    // A customer without a currency buys in the one chosen among those the plan sells: the plan's
    // alone is no choice. One billing nothing fixes none (ADR-0028).
    const sold = [
      ...new Set(
        [version.currency, ...pricedCurrencies(raw)]
          .filter(c => Boolean(c?.trim()))
          .map(c => c.trim().toUpperCase())
      ),
    ]
    const choices =
      !customerQuery.data?.customer || customerCurrency || billsNothing ? undefined : sold
    const picked =
      choices &&
      (choices.find(c => c === chosen?.trim().toUpperCase()) ??
        (choices.length === 1 ? choices[0] : undefined))
    if (choices && !picked) return { options, choices }
    const sale = newSubscriptionSale(options, raw, {
      customerCurrency: customerCurrency || picked,
      planCurrency: version.currency,
      handle: option,
      free: billsNothing
        ? { tenantCurrency: tenantCurrency || version.currency, addsCharge }
        : undefined,
    })
    return {
      options,
      option: sale.option,
      handle: sale.option && optionHandle(sale.option),
      currency: sale.currency,
      components: inOption(raw, sale.option, sale.currency),
      unsold: sale.unsold,
      choices,
    }
  }, [
    version,
    raw,
    customerQuery.data?.customer,
    customerCurrency,
    chosen,
    option,
    billsNothing,
    tenantCurrency,
    addsCharge,
  ])
}
