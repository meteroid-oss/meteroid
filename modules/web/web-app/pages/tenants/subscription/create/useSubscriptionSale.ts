import { useMemo } from 'react'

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
}

/** The option and currency the new subscription is sold in, and its charges' prices there. */
export const useSubscriptionSale = ({
  planVersionId,
  customerId,
  option,
  components,
  addOns,
}: {
  planVersionId?: string
  customerId?: string
  option?: string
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
    const sale = newSubscriptionSale(options, raw, {
      customerCurrency,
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
    }
  }, [version, raw, customerCurrency, option, billsNothing, tenantCurrency, addsCharge])
}
