import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  CheckboxFormField,
  Form,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useEffect } from 'react'
import { useParams } from 'react-router'
import { toast } from 'sonner'
import { z } from 'zod'

import { InlineLoading } from '@/components/Loading'
import { hubspotIntegrationSchema } from '@/features/settings/integrations/schemas'
import { useDismissRouteModal } from '@/hooks/useDismissRouteModal'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import {
  listConnectors,
  updateHubspotConnector,
} from '@/rpc/api/connectors/v1/connectors-ConnectorsService_connectquery'

export const EditHubspotIntegrationModal = () => {
  const closeModal = useDismissRouteModal()

  const { connectionId } = useParams()

  const connectorsQuery = useQuery(listConnectors, {})

  const methods = useZodForm({
    mode: 'onChange',
    schema: hubspotIntegrationSchema,
    defaultValues: {
      autoSync: false,
    },
  })

  const connection = connectorsQuery.data?.connectors.find(conn => conn.id === connectionId)

  // `reset` is stable, where `methods` changes with the form state (the Save button reads it).
  const { reset } = methods
  useEffect(() => {
    if (connection?.data?.data?.case == 'hubspot') {
      reset({
        autoSync: connection.data.data.value.autoSync,
      })
    }
  }, [connection, reset])

  const queryClient = useQueryClient()
  const updateHubspotConnectorMutation = useMutation(updateHubspotConnector, {
    onSuccess: () => {
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listConnectors,
          cardinality: 'finite',
        }),
      })
      toast.success('Connection updated!')
    },
    onError: error => {
      toast.error(
        `Connection update failure. ${error instanceof Error ? error.message : 'Unknown error'}`
      )
    },
  })

  const onSubmit = async (data: z.infer<typeof hubspotIntegrationSchema>) => {
    await updateHubspotConnectorMutation.mutateAsync({
      id: connectionId,
      autoSync: data.autoSync,
    })
    closeModal()
  }

  if (!connection) {
    return <InlineLoading />
  }

  return (
    <Dialog open onOpenChange={open => !open && closeModal()}>
      <DialogContent size="sm">
        <Form {...methods}>
          <form autoComplete="off" className="grid gap-4" onSubmit={methods.handleSubmit(onSubmit)}>
            <DialogHeader>
              <DialogTitle>Edit Hubspot integration</DialogTitle>
              <DialogDescription className="sr-only">
                Hubspot synchronization settings.
              </DialogDescription>
            </DialogHeader>
            <CheckboxFormField
              label="Auto-sync new data between Meteroid and Hubspot"
              control={methods.control}
              name="autoSync"
            />
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => closeModal()}>
                Cancel
              </Button>
              <Button
                type="submit"
                disabled={!methods.formState.isDirty || updateHubspotConnectorMutation.isPending}
              >
                Save changes
              </Button>
            </DialogFooter>
          </form>
        </Form>
      </DialogContent>
    </Dialog>
  )
}
