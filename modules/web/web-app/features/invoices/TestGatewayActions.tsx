import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import { Button } from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { FlaskConical } from 'lucide-react'
import { toast } from 'sonner'

import { eventReachedInvoice, testGatewayActionsFor } from '@/features/payments/testGateway'
import { invalidateSubscriptionBilling } from '@/features/subscriptions/invalidateSubscriptionBilling'
import {
  getInvoice,
  simulateTestGatewayEvent,
} from '@/rpc/api/invoices/v1/invoices-InvoicesService_connectquery'
import { Transaction } from '@/rpc/api/invoices/v1/models_pb'
import { useConfirmationModal } from 'providers/ConfirmationProvider'

import type { GetInvoiceResponse } from '@/rpc/api/invoices/v1/invoices_pb'
import type { QueryClient } from '@tanstack/react-query'

const POLL_EVERY_MS = 1_000
const POLL_ATTEMPTS = 10

/** Refetches the invoice until the event reaches it (a worker applies it), then its subscription. */
const followEvent = async (queryClient: QueryClient, invoiceId: string | undefined) => {
  if (!invoiceId) {
    return queryClient.invalidateQueries({
      queryKey: createConnectQueryKey({ schema: getInvoice, cardinality: undefined }),
    })
  }
  const queryKey = createConnectQueryKey({
    schema: getInvoice,
    input: { id: invoiceId },
    cardinality: 'finite',
  })
  const read = () =>
    queryClient
      .getQueriesData<GetInvoiceResponse>({ queryKey })
      .find(([, data]) => data?.invoice)?.[1]?.invoice
  const before = read()
  let after = before
  for (let attempt = 0; attempt < POLL_ATTEMPTS; attempt++) {
    if (attempt > 0) await new Promise(resolve => setTimeout(resolve, POLL_EVERY_MS))
    await queryClient.invalidateQueries({ queryKey })
    after = read()
    if (!before || !after || eventReachedInvoice(before, after)) break
  }
  const subscriptionId = after?.subscriptionId ?? before?.subscriptionId
  if (subscriptionId) await invalidateSubscriptionBilling(queryClient, subscriptionId)
}

/**
 * The provider events a merchant would otherwise wait for (or post by hand) on a test-gateway
 * transaction. Renders nothing for real providers.
 */
export const TestGatewayActions = ({ transaction }: { transaction: Transaction }) => {
  const queryClient = useQueryClient()
  const simulate = useMutation(simulateTestGatewayEvent, {
    onSuccess: () => followEvent(queryClient, transaction.invoiceId),
    onError: err => toast.error(err.rawMessage || 'The simulated event was refused'),
  })

  const showConfirmModal = useConfirmationModal()
  const actions = testGatewayActionsFor(transaction)
  if (actions.length === 0) return null

  const run = (action: (typeof actions)[number]) => {
    const mutate = () => simulate.mutate({ transactionId: transaction.id, event: action.event })
    if (!action.confirm) return mutate()
    showConfirmModal(mutate, { header: action.label, message: action.confirm })
  }

  return (
    <div className="flex items-center gap-1 text-[11px] text-muted-foreground mt-1">
      <FlaskConical size={12} className="shrink-0" />
      <span>Test gateway:</span>
      {actions.map(action => (
        <Button
          key={action.event}
          type="button"
          variant="ghost"
          size="sm"
          className="h-5 px-1.5 text-[11px]"
          disabled={simulate.isPending}
          onClick={() => run(action)}
        >
          {action.label}
        </Button>
      ))}
    </div>
  )
}
