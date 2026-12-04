import { createQueryOptions, skipToken, useTransport } from '@connectrpc/connect-query'
import { useQueries } from '@tanstack/react-query'

import { useQuery } from '@/lib/connectrpc'
import { listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { PlanStatus } from '@/rpc/api/plans/v1/models_pb'
import {
  getPlanWithVersionByVersionId,
  listPlans,
} from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { listPriceComponents } from '@/rpc/api/pricecomponents/v1/pricecomponents-PriceComponentsService_connectquery'
import { listPricesByProduct } from '@/rpc/api/prices/v1/prices-PricesService_connectquery'
import { getQuote } from '@/rpc/api/quotes/v1/quotes-QuotesService_connectquery'

/** Loads what's needed to pre-fill the quote form from an existing quote. */
export const useQuoteFormSource = (quoteId: string | undefined) => {
  const quoteQuery = useQuery(getQuote, { id: quoteId ?? '' }, { enabled: Boolean(quoteId) })
  const quote = quoteQuery.data?.quote
  const planVersionId = quote?.quote?.planVersionId

  const priceComponentsQuery = useQuery(
    listPriceComponents,
    { planVersionId: planVersionId ?? '' },
    { enabled: Boolean(planVersionId) }
  )

  // Its options, to tell which one the quote's lines were priced in.
  const versionQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: planVersionId ?? '' },
    { enabled: Boolean(planVersionId) }
  )

  // Same query as the editor's: the catalog prices the quote's add-on lines are bought on.
  const addOnsQuery = useQuery(
    listAddOns,
    planVersionId ? { planVersionId, pagination: { perPage: 100, page: 0 } } : skipToken
  )

  // A line's own price is made on its add-on's product: read whole, as the editor edits it.
  const transport = useTransport()
  const customProducts = [
    ...new Set(
      (quote?.addOns ?? []).flatMap(line => {
        const productId = line.customPrice
          ? addOnsQuery.data?.addOns.find(a => a.id === line.addOnId)?.productId
          : undefined
        return productId ? [productId] : []
      })
    ),
  ]
  // A failed lookup leaves a custom price rebuilt from the line's stored fee.
  const ownPrices = useQueries({
    queries: customProducts.map(productId =>
      createQueryOptions(listPricesByProduct, { productId }, { transport })
    ),
    combine: results =>
      results.some(r => r.isPending) ? undefined : results.flatMap(r => r.data?.prices ?? []),
  })

  // Same query as SubscribablePlanVersionSelect: only active versions can be picked.
  const plansQuery = useQuery(listPlans, {
    filters: { statuses: [PlanStatus.ACTIVE], types: [] },
  })

  const planComponents = priceComponentsQuery.data?.components
  const plans = plansQuery.data?.plans
  // A failed lookup only loses the option guess: the editor then shows the default one.
  const versionSettled = !planVersionId || !versionQuery.isLoading
  // Without them a line's prices can't be told apart: the editor waits.
  const addOns = addOnsQuery.data?.addOns

  return {
    quote,
    planComponents,
    planOptions: versionQuery.data?.plan?.version?.options,
    planOptionsReady: versionSettled,
    addOns,
    ownPrices,
    planVersionIsActive: Boolean(plans?.some(p => p.activeVersion?.id === planVersionId)),
    isReady: Boolean(quote && planComponents && plans && versionSettled && addOns && ownPrices),
    isError: quoteQuery.isError || addOnsQuery.isError,
  }
}
