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

import { useDismissRouteModal } from '@/hooks/useDismissRouteModal'
import { connectPennylane } from '@/rpc/api/connectors/v1/connectors-ConnectorsService_connectquery'

export const PennylaneIntegrationModal = () => {
  const closeModal = useDismissRouteModal()

  const connectPennylaneMutation = useMutation(connectPennylane, {
    onSuccess: resp => {
      window.location.href = resp.authUrl
    },
  })

  const onConfirm = async () => {
    try {
      await connectPennylaneMutation.mutateAsync({
        data: {},
      })
    } catch (error) {
      toast.error(`Failed to connect: ${error instanceof Error ? error.message : 'Unknown error'}`)
    }
  }

  return (
    <Dialog open onOpenChange={open => !open && closeModal()}>
      <DialogContent size="sm">
        <DialogHeader>
          <DialogTitle>Connect Pennylane</DialogTitle>
          <DialogDescription>
            Connect your Pennylane account to synchronize your financial data. You will be
            redirected to Pennylane to sign in and authorize the connection.
          </DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={closeModal}>
            Cancel
          </Button>
          <Button
            type="button"
            autoFocus
            disabled={connectPennylaneMutation.isPending}
            onClick={onConfirm}
          >
            Connect Pennylane
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
