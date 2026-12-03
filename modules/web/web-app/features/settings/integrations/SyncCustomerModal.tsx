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

import {
  syncToHubspot,
  syncToPennylane,
} from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'

export const enum IntegrationType {
  Hubspot = 'Hubspot',
  Pennylane = 'Pennylane',
}

interface CustomerProps {
  id: string
  name: string
  integrationType: IntegrationType
  onClose: () => void
}

export const SyncCustomerModal = ({ id, name, integrationType, onClose }: CustomerProps) => {
  const syncToHubspotMutation = useMutation(syncToHubspot, {
    onSuccess: () => {
      toast.success('Sync request sent!')
    },
  })

  const syncToPennylaneMutation = useMutation(syncToPennylane, {
    onSuccess: () => {
      toast.success('Sync request sent!')
    },
  })

  const onConfirm = async () => {
    try {
      if (integrationType === IntegrationType.Pennylane) {
        await syncToPennylaneMutation.mutateAsync({
          customerIds: [id],
        })
      } else if (integrationType === IntegrationType.Hubspot) {
        await syncToHubspotMutation.mutateAsync({
          customerIds: [id],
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
              {name}: sync customer data to {integrationType}
            </DialogTitle>
            <DialogDescription>
              Send a request to sync customer data to {integrationType}. It might take a few minutes
              to get processed.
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
