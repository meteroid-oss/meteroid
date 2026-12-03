import { useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@md/ui'
import { toast } from 'sonner'

import { syncToHubspot } from '@/rpc/api/subscriptions/v1/subscriptions-SubscriptionsService_connectquery'

export const enum IntegrationType {
  Hubspot = 'Hubspot',
}

interface SubscriptionProps {
  id: string
  customerName: string
  integrationType: IntegrationType
  onClose: () => void
}

export const SyncSubscriptionModal = ({
  id,
  customerName,
  integrationType,
  onClose,
}: SubscriptionProps) => {
  const syncToHubspotMutation = useMutation(syncToHubspot, {
    onSuccess: () => {
      toast.success('Sync request sent!')
    },
  })

  const onConfirm = async () => {
    try {
      if (integrationType === IntegrationType.Hubspot) {
        await syncToHubspotMutation.mutateAsync({
          subscriptionIds: [id],
        })
      }
    } catch (error) {
      toast.error(
        `Failed to send sync request: ${error instanceof Error ? error.message : 'Unknown error'}`
      )
    }
    onClose()
  }

  return (
    <Dialog open onOpenChange={open => !open && onClose()}>
      <DialogContent size="sm">
        <form
          className="grid gap-4"
          onSubmit={event => {
            event.preventDefault()
            void onConfirm()
          }}
        >
          <DialogHeader>
            <DialogTitle>
              {customerName}: sync subscription data to {integrationType}
            </DialogTitle>
            <DialogDescription>
              Send a request to sync subscription data to {integrationType}. It might take a few
              minutes to get processed.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" autoFocus>
              Send sync request
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
