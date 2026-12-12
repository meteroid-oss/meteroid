import { useMutation } from '@connectrpc/connect-query'
import { toast } from 'sonner'

import { generateCustomerPortalToken } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'

/** Copies a portal link the customer opens to add a payment method; it lasts 24 hours. */
export const PaymentMethodLinkButton = ({ customerId }: { customerId: string }) => {
  const portalToken = useMutation(generateCustomerPortalToken, {
    onSuccess: async data => {
      const url = `${window.location.origin}/portal/customer?token=${data.token}`
      try {
        await navigator.clipboard.writeText(url)
        toast.success('Link copied: the customer can add a payment method with it for 24 hours')
      } catch {
        toast.error('Could not copy the link')
      }
    },
    onError: error => toast.error(`Could not create the link: ${error.message}`),
  })
  return (
    <button
      type="button"
      className="text-xs font-medium text-foreground underline-offset-2 hover:underline disabled:opacity-50"
      disabled={portalToken.isPending}
      onClick={() => portalToken.mutate({ customerId })}
    >
      Copy a link to add one
    </button>
  )
}
