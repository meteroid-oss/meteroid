import { useMutation } from '@connectrpc/connect-query'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
} from '@md/ui'
import { Building, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'

import { CardBrandLogo } from '@/features/checkout/components/CardBrandLogo'
import { paymentMethodParts } from '@/features/credit/paymentMethods'
import { removeCustomerPaymentMethod } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import {
  CustomerPaymentMethod,
  CustomerPaymentMethod_PaymentMethodTypeEnum,
} from '@/rpc/api/customers/v1/models_pb'

interface PaymentMethodsCardProps {
  paymentMethods: CustomerPaymentMethod[]
  currentPaymentMethodId?: string
  customerId?: string
  canManage?: boolean
  onRemoved?: () => void
}

export const PaymentMethodsCard = ({
  paymentMethods,
  currentPaymentMethodId,
  customerId,
  canManage,
  onRemoved,
}: PaymentMethodsCardProps) => {
  const [removing, setRemoving] = useState<CustomerPaymentMethod | null>(null)
  const removeMutation = useMutation(removeCustomerPaymentMethod, {
    onSuccess: () => {
      toast.success('Payment method removed')
      onRemoved?.()
    },
    onError: error => toast.error(`Failed to remove the payment method: ${error.message}`),
  })

  if (!paymentMethods || paymentMethods.length === 0) {
    return <div className="text-[13px] text-muted-foreground">No payment methods on file</div>
  }

  return (
    <div className="space-y-3">
      {paymentMethods.map(method => {
        const isCard = method.paymentMethodType === CustomerPaymentMethod_PaymentMethodTypeEnum.CARD
        const isDefault = method.id === currentPaymentMethodId
        const { name, digits } = paymentMethodParts(method)

        return (
          <div key={method.id} className="flex items-center justify-between">
            <div className="flex items-center gap-2.5">
              {isCard ? (
                <>
                  {method.cardBrand && <CardBrandLogo brand={method.cardBrand} />}
                  <div>
                    <div className="text-[13px] font-medium">{digits ?? name}</div>
                    {method.cardExpMonth && method.cardExpYear && (
                      <div className="text-xs text-muted-foreground">
                        Expires {method.cardExpMonth.toString().padStart(2, '0')}/
                        {method.cardExpYear}
                      </div>
                    )}
                  </div>
                </>
              ) : (
                <>
                  <Building size={16} className="text-muted-foreground" />
                  <div>
                    <div className="text-[13px] font-medium">{name}</div>
                    {digits && <div className="text-xs text-muted-foreground">{digits}</div>}
                  </div>
                </>
              )}
            </div>
            <div className="flex items-center gap-1">
              {isDefault && (
                <span className="text-xs text-muted-foreground bg-secondary px-2 py-0.5 rounded">
                  Default
                </span>
              )}
              {canManage && customerId && (
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label="Remove payment method"
                  disabled={removeMutation.isPending}
                  onClick={() => setRemoving(method)}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              )}
            </div>
          </div>
        )
      })}
      <AlertDialog open={!!removing} onOpenChange={open => !open && setRemoving(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Remove this payment method?</AlertDialogTitle>
            <AlertDialogDescription>
              It is detached at the payment provider and can no longer be charged. Subscriptions it
              pays fall back to the customer&apos;s other payment methods, or to dunning when none
              is left.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => {
                if (removing && customerId) {
                  removeMutation.mutate({ customerId, paymentMethodId: removing.id })
                }
                setRemoving(null)
              }}
            >
              Remove
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  )
}
