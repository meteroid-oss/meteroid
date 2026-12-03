import { ConnectError } from '@connectrpc/connect'
import {
  createConnectQueryKey,
  createQueryOptions,
  useMutation,
  useTransport,
} from '@connectrpc/connect-query'
import { useQueryClient } from '@tanstack/react-query'
import { useCallback } from 'react'
import { toast } from 'sonner'

import { PlanOverview } from '@/rpc/api/plans/v1/models_pb'
import {
  getPlanPricingPage,
  getPricingPage,
  updatePlanPricingPage,
} from '@/rpc/api/pricingpage/v1/pricingpage-PricingPageService_connectquery'

/**
 * Marks a plan most popular on its product line's pricing page, or unmarks it: its card's copy
 * saved back with the mark changed (the server unmarks the line's other plans). Copy only: no new
 * version.
 */
export const usePopularMark = () => {
  const transport = useTransport()
  const queryClient = useQueryClient()
  const { mutateAsync } = useMutation(updatePlanPricingPage)

  return useCallback(
    async (plan: PlanOverview, popular: boolean) => {
      try {
        const { page } = await queryClient.fetchQuery(
          createQueryOptions(getPlanPricingPage, { planId: plan.id }, { transport })
        )
        // The copy as stored, its mark changed.
        const { $typeName: _, $unknown: __, ...copy } = page ?? { planId: plan.id }
        await mutateAsync({ page: { ...copy, planId: plan.id, popular } })
        // Every product line's page and every plan's copy read the same service.
        await queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({
            schema: getPricingPage.parent,
            cardinality: undefined,
          }),
        })
        toast.success(
          popular ? `${plan.name} is marked most popular` : `${plan.name} is no longer most popular`
        )
      } catch (error) {
        toast.error(
          (error instanceof ConnectError && error.rawMessage) ||
            'The most popular plan could not be saved'
        )
      }
    },
    [mutateAsync, queryClient, transport]
  )
}
