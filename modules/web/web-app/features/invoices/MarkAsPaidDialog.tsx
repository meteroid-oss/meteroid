import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
  Label,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { format, formatISO } from 'date-fns'
import { useState } from 'react'
import { toast } from 'sonner'

import { formatCurrency, toMajor } from '@/lib/utils/numbers'
import {
  getInvoice,
  listInvoices,
  markInvoiceAsPaid,
} from '@/rpc/api/invoices/v1/invoices-InvoicesService_connectquery'

interface MarkAsPaidDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  invoiceId: string
  invoiceNumber: string
  currency: string
  amountDue: bigint
}

export const MarkAsPaidDialog: React.FC<MarkAsPaidDialogProps> = ({
  open,
  onOpenChange,
  invoiceId,
  invoiceNumber,
  currency,
  amountDue,
}) => {
  const totalAmount = toMajor(amountDue, currency)
  const queryClient = useQueryClient()
  const [paymentDate, setPaymentDate] = useState('')
  const [reference, setReference] = useState('')
  const [isSubmitting, setIsSubmitting] = useState(false)

  const markAsPaidMutation = useMutation(markInvoiceAsPaid, {
    onSuccess: async () => {
      await Promise.all([
        queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({
            schema: getInvoice,
            input: { id: invoiceId },
            cardinality: 'finite',
          }),
        }),
        queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({
            schema: listInvoices.parent,
            cardinality: undefined,
          }),
        }),
      ])
    },
  })

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault()

    setIsSubmitting(true)

    try {
      await markAsPaidMutation.mutateAsync({
        invoiceId,
        totalAmount,
        // With the operator's UTC offset: the server refuses a date later than their today.
        paymentDate: paymentDate ? formatISO(new Date(paymentDate)) : undefined,
        reference: reference || undefined,
      })

      toast.success(`Invoice ${invoiceNumber} scheduled to be marked as paid`)

      // Reset form and close dialog
      setPaymentDate('')
      setReference('')
      onOpenChange(false)
    } catch (error) {
      console.error('Error marking invoice as paid:', error)
      toast.error(error instanceof Error ? error.message : 'Failed to mark invoice as paid')
    } finally {
      setIsSubmitting(false)
    }
  }

  const handleCancel = () => {
    setPaymentDate('')
    setReference('')
    onOpenChange(false)
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent size="md">
        <DialogHeader>
          <DialogTitle>Mark invoice as paid</DialogTitle>
          <DialogDescription>
            Invoice {invoiceNumber} will be scheduled to be marked as paid. A manual payment
            transaction will be recorded for the entire amount due. The payment status will update
            shortly after confirmation.
          </DialogDescription>
        </DialogHeader>

        <div className="bg-muted/50 rounded-lg p-4 flex items-start gap-3">
          <div className="text-sm text-muted-foreground">
            <div className="font-medium mb-1">Amount:</div>
            <div className="text-lg font-semibold text-foreground">
              {formatCurrency(amountDue, currency)}
            </div>
            <div className="mt-2 text-xs">
              For partial payments, please use the &quot;Add manual payment&quot; option instead.
            </div>
          </div>
        </div>

        <form onSubmit={handleSubmit} className="space-y-4">
          <div className="space-y-2">
            <Label htmlFor="paymentDate">Payment date</Label>
            <Input
              id="paymentDate"
              type="datetime-local"
              value={paymentDate}
              max={format(new Date(), "yyyy-MM-dd'T'23:59")}
              onChange={e => setPaymentDate(e.target.value)}
              placeholder="Leave empty for current date/time"
            />
            <p className="text-xs text-muted-foreground">
              Optional. Defaults to current date/time if not specified.
            </p>
          </div>

          <div className="space-y-2">
            <Label htmlFor="reference">Reference / note</Label>
            <Input
              id="reference"
              type="text"
              value={reference}
              onChange={e => setReference(e.target.value)}
              placeholder="e.g., Check #12345 or Bank Transfer"
            />
            <p className="text-xs text-muted-foreground">
              Optional. Add a reference or note for this payment.
            </p>
          </div>

          <DialogFooter>
            <Button type="button" variant="outline" onClick={handleCancel} disabled={isSubmitting}>
              Cancel
            </Button>
            <Button type="submit" disabled={isSubmitting}>
              {isSubmitting ? 'Marking as paid…' : 'Mark as paid'}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
