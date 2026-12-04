import { skipToken } from '@connectrpc/connect-query'
import { keepPreviousData } from '@tanstack/react-query'
import { useMemo } from 'react'

import { useDebounceValue } from '@/hooks/useDebounce'
import { useQuery } from '@/lib/connectrpc'
import { previewCreateSubscription } from '@/rpc/api/subscriptions/v1/subscriptions-SubscriptionsService_connectquery'

import { buildCreateSubscriptionMessage } from './request'
import { startOfferIssue } from './trial'
import { useSubscriptionSale } from './useSubscriptionSale'

import type { CreateSubscriptionState } from './state'

const bigintSafe = (_: string, v: unknown) => (typeof v === 'bigint' ? v.toString() : v)

/**
 * The server's preview of the subscription as it stands: its first invoice, as creation would bill
 * it. Asked once the edits settle; the last preview stays shown meanwhile.
 */
export const useCreatePreview = (state: CreateSubscriptionState) => {
  const sale = useSubscriptionSale(state)
  const input = useMemo(
    () =>
      sale.currency && state.customerId && state.planVersionId && !startOfferIssue(state)
        ? buildCreateSubscriptionMessage(state, sale.currency, sale.handle)
        : undefined,
    [state, sale.currency, sale.handle]
  )
  const key = input ? JSON.stringify(input, bigintSafe) : ''
  const settled = useDebounceValue(key, 400)
  const query = useQuery(
    previewCreateSubscription,
    input && settled === key ? { subscription: input } : skipToken,
    { placeholderData: keepPreviousData, retry: false }
  )
  return { ...query, currency: sale.currency }
}
