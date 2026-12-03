import { useMutation } from '@connectrpc/connect-query'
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
import { toast } from 'sonner'
import { z } from 'zod'

import { hubspotIntegrationSchema } from '@/features/settings/integrations/schemas'
import { useDismissRouteModal } from '@/hooks/useDismissRouteModal'
import { useZodForm } from '@/hooks/useZodForm'
import { connectHubspot } from '@/rpc/api/connectors/v1/connectors-ConnectorsService_connectquery'

export const HubspotIntegrationModal = () => {
  const closeModal = useDismissRouteModal()

  const methods = useZodForm({
    mode: 'onChange',
    schema: hubspotIntegrationSchema,
    defaultValues: {
      autoSync: true,
    },
  })

  const connectHubspotMutation = useMutation(connectHubspot, {
    onSuccess: resp => {
      window.location.href = resp.authUrl
    },
  })

  const onSubmit = async (data: z.infer<typeof hubspotIntegrationSchema>) => {
    try {
      await connectHubspotMutation.mutateAsync({
        autoSync: data.autoSync,
      })
    } catch (error) {
      toast.error(`Failed to connect. ${error instanceof Error ? error.message : 'Unknown error'}`)
    }
  }

  return (
    <Dialog open onOpenChange={open => !open && closeModal()}>
      <DialogContent size="sm">
        <Form {...methods}>
          <form autoComplete="off" className="grid gap-4" onSubmit={methods.handleSubmit(onSubmit)}>
            <DialogHeader>
              <DialogTitle>Connect Hubspot</DialogTitle>
              <DialogDescription>
                Connect your Hubspot account to synchronize your CRM data.
              </DialogDescription>
            </DialogHeader>
            <CheckboxFormField
              label="Auto-sync new data between Meteroid and Hubspot"
              control={methods.control}
              name="autoSync"
            />
            <DialogFooter>
              <Button type="button" variant="outline" onClick={closeModal}>
                Cancel
              </Button>
              <Button type="submit" disabled={connectHubspotMutation.isPending}>
                Connect Hubspot
              </Button>
            </DialogFooter>
          </form>
        </Form>
      </DialogContent>
    </Dialog>
  )
}
