import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Form,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { CoinsIcon } from 'lucide-react'
import { useNavigate } from 'react-router'
import { toast } from 'sonner'
import { z } from 'zod'

import { CurrencySelect } from '@/components/CurrencySelect'
import { useBasePath } from '@/hooks/useBasePath'
import { useTenant } from '@/hooks/useTenant'
import { useZodForm } from '@/hooks/useZodForm'
import { rpcErrorMessage } from '@/lib/rpcError'
import { makePlanPaid } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { listPriceComponents } from '@/rpc/api/pricecomponents/v1/pricecomponents-PriceComponentsService_connectquery'

const schema = z.object({
  currency: z.string().min(1, 'Choose a currency'),
})

type Values = z.infer<typeof schema>

/** Where a Free plan would offer a price: opens `MakePlanPaidDialog`. */
export const MakePaidButton = ({ onClick }: { onClick: () => void }) => (
  <Button
    type="button"
    variant="ghost"
    size="sm"
    hasIcon
    className="text-muted-foreground hover:text-foreground"
    onClick={onClick}
  >
    <CoinsIcon size={14} /> Make it paid
  </Button>
)

/** "Make it paid": a Free plan becomes a Standard one sold in the currency picked, in its draft. */
export const MakePlanPaidDialog = ({
  planId,
  planLocalId,
  onClose,
}: {
  planId: string
  planLocalId: string
  onClose: () => void
}) => {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const basePath = useBasePath()
  const reportingCurrency = useTenant().tenant?.reportingCurrency ?? ''

  const methods = useZodForm({
    schema,
    defaultValues: { currency: reportingCurrency },
  })

  const mutation = useMutation(makePlanPaid, {
    onSuccess: async () => {
      await Promise.all([
        // The plans service's queries: the plan, its versions, the lists.
        queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({ schema: makePlanPaid.parent, cardinality: undefined }),
        }),
        queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({
            schema: listPriceComponents.parent,
            cardinality: undefined,
          }),
        }),
      ])
      onClose()
      navigate(`${basePath}/plans/${planLocalId}/draft`)
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The plan could not be made paid')),
  })

  const onSubmit = (values: Values) =>
    mutation.mutateAsync({ planId, currency: values.currency }).catch(() => undefined)

  return (
    <Dialog open onOpenChange={open => !open && onClose()}>
      <DialogContent size="md">
        <DialogHeader>
          <DialogTitle>Make it paid</DialogTitle>
        </DialogHeader>
        <Form {...methods}>
          <form onSubmit={methods.handleSubmit(onSubmit)} className="space-y-4">
            <CurrencySelect
              control={methods.control}
              name="currency"
              layout="vertical"
              placeholder="Choose a currency"
            />
            <DialogFooter>
              <Button type="button" variant="outline" onClick={onClose}>
                Cancel
              </Button>
              <Button type="submit" disabled={mutation.isPending}>
                {mutation.isPending ? 'Saving…' : 'Make it paid'}
              </Button>
            </DialogFooter>
          </form>
        </Form>
      </DialogContent>
    </Dialog>
  )
}
