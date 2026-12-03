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

import { syncCreditNoteToPennylane } from '@/rpc/api/creditnotes/v1/creditnotes-CreditNotesService_connectquery'

import { IntegrationType } from './SyncInvoiceModal'

interface CreditNoteProps {
  id: string
  creditNoteNumber: string
  integrationType: IntegrationType
  onClose: () => void
}

export const SyncCreditNoteModal = ({
  id,
  creditNoteNumber,
  integrationType,
  onClose,
}: CreditNoteProps) => {
  const syncMutation = useMutation(syncCreditNoteToPennylane, {
    onSuccess: () => {
      toast.success('Sync request sent!')
    },
  })

  const onConfirm = async () => {
    try {
      if (integrationType === IntegrationType.Pennylane) {
        await syncMutation.mutateAsync({ creditNoteIds: [id] })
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
              {creditNoteNumber}: sync credit note data to {integrationType}
            </DialogTitle>
            <DialogDescription>
              Send a request to sync credit note data to {integrationType}. It might take a few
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
