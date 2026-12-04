import { ConnectError } from '@connectrpc/connect'
import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Form,
  InputFormField,
  SelectFormField,
  SelectItem,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
  SwitchFormField,
  TextareaFormField,
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { InfoIcon } from 'lucide-react'
import { useEffect, useState } from 'react'
import { toast } from 'sonner'
import { z } from 'zod'

import {
  CustomPropertiesFields,
  parseCustomProperties,
  serializeCustomProperties,
} from '@/features/customproperties/CustomPropertiesFields'
import { useResourceTypes } from '@/features/resources/hooks'
import { PaymentMethodRows } from '@/features/subscriptions/PaymentMethodRows'
import { SubscribedFor } from '@/features/subscriptions/SubscribedFor'
import { paymentChoiceOf, paymentMethodsPatch } from '@/features/subscriptions/paymentMethods'
import { useZodForm } from '@/hooks/useZodForm'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import { Subscription } from '@/rpc/api/subscriptions/v1/models_pb'
import {
  getSubscriptionDetails,
  listSubscriptions,
  listUnattributedUsage,
  updateSubscription,
} from '@/rpc/api/subscriptions/v1/subscriptions-SubscriptionsService_connectquery'

const editSubscriptionSchema = z.object({
  chargeAutomatically: z.boolean(),
  autoAdvanceInvoices: z.boolean(),
  netTerms: z.coerce.number().int().min(0).max(365),
  invoiceMemo: z.string().max(500).optional(),
  purchaseOrder: z.string().max(100).optional(),
  paymentMethodsType: z.enum(['online', 'bankTransfer', 'external']),
  cardEnabled: z.boolean(),
  directDebitEnabled: z.boolean(),
  bankAccountId: z.string().optional(),
  customProperties: z.record(z.string(), z.unknown()).optional(),
})

type EditSubscriptionFormValues = z.infer<typeof editSubscriptionSchema>

interface EditSubscriptionModalProps {
  subscription: Subscription
  /** "Subscribed for" is fixed once active; a draft can change it. */
  resourceEditable: boolean
  onClose: () => void
  onSuccess?: () => void
}

export const EditSubscriptionModal = ({
  subscription,
  resourceEditable,
  onClose,
  onSuccess,
}: EditSubscriptionModalProps) => {
  const queryClient = useQueryClient()
  const { hasTypes } = useResourceTypes()

  const methods = useZodForm({
    schema: editSubscriptionSchema,
    defaultValues: {
      chargeAutomatically: subscription.chargeAutomatically,
      autoAdvanceInvoices: subscription.autoAdvanceInvoices,
      netTerms: subscription.netTerms,
      invoiceMemo: subscription.invoiceMemo ?? '',
      purchaseOrder: subscription.purchaseOrder ?? '',
      ...paymentChoiceOf(subscription.paymentMethodsConfig),
      customProperties: parseCustomProperties(subscription.customProperties),
    },
    mode: 'onSubmit',
  })

  // Watch payment methods type and charge automatically for cross-validation
  const [paymentMethodsType, chargeAutomatically] = methods.watch([
    'paymentMethodsType',
    'chargeAutomatically',
  ])
  const [resourceId, setResourceId] = useState(subscription.resourceId)
  const [cardEnabled, directDebitEnabled, bankAccountId] = methods.watch([
    'cardEnabled',
    'directDebitEnabled',
    'bankAccountId',
  ])
  const payment = { paymentMethodsType, cardEnabled, directDebitEnabled, bankAccountId }

  // Auto-disable chargeAutomatically when Bank or External payment methods selected
  useEffect(() => {
    if (
      (paymentMethodsType === 'bankTransfer' || paymentMethodsType === 'external') &&
      chargeAutomatically
    ) {
      methods.setValue('chargeAutomatically', false)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [paymentMethodsType, chargeAutomatically])

  const updateMutation = useMutation(updateSubscription, {
    onSuccess: () => {
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getSubscriptionDetails,

          input: {
            subscriptionId: subscription.id,
          },

          cardinality: 'finite',
        }),
      })
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: listSubscriptions, cardinality: undefined }),
      })
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: listUnattributedUsage, cardinality: undefined }),
      })
      toast.success('Subscription updated')
      onSuccess?.()
      onClose()
    },
    onError: error => {
      const message = ConnectError.from(error).rawMessage
      toast.error(`Failed to update subscription: ${message || 'Unknown error'}`)
    },
  })

  const onSubmit = async (values: EditSubscriptionFormValues) => {
    await updateMutation.mutateAsync({
      subscriptionId: subscription.id,
      chargeAutomatically: values.chargeAutomatically,
      autoAdvanceInvoices: values.autoAdvanceInvoices,
      netTerms: values.netTerms,
      invoiceMemo: values.invoiceMemo || undefined,
      purchaseOrder: values.purchaseOrder || undefined,
      // Unchanged, left out: what the subscription was given (an account, a method off) stays.
      paymentMethodsConfig: paymentMethodsPatch(subscription.paymentMethodsConfig, values),
      customProperties: serializeCustomProperties(values.customProperties),
      resource:
        resourceEditable && resourceId !== subscription.resourceId ? { resourceId } : undefined,
    })
  }

  // Can only enable charge automatically with online payment methods
  const canChargeAutomatically = paymentMethodsType === 'online'

  return (
    <SidePanel
      open
      onOpenChange={open => !open && onClose()}
      size="md"
      dirty={methods.formState.isDirty || resourceId !== subscription.resourceId}
    >
      <Form {...methods}>
        <form
          onSubmit={methods.handleSubmit(onSubmit)}
          className="flex min-h-0 w-full flex-1 flex-col"
        >
          <SidePanelHeader
            title="Billing settings"
            description="Update billing configuration for this subscription."
          />
          <SidePanelBody>
            <SidePanelSection title="Payment">
              <SelectFormField
                name="paymentMethodsType"
                label="Payment methods"
                control={methods.control}
                labelTooltip={
                  <TooltipProvider>
                    <Tooltip>
                      <TooltipTrigger asChild>
                        <InfoIcon className="h-4 w-4 text-muted-foreground cursor-help" />
                      </TooltipTrigger>
                      <TooltipContent className="max-w-80">
                        Online: Use card and/or direct debit payments.
                        <br />
                        Bank Transfer: Invoice with bank transfer instructions.
                        <br />
                        External: Manage payment collection outside the system.
                      </TooltipContent>
                    </Tooltip>
                  </TooltipProvider>
                }
              >
                <SelectItem value="online">Online (card / direct debit)</SelectItem>
                <SelectItem value="bankTransfer">Bank transfer</SelectItem>
                <SelectItem value="external">External</SelectItem>
              </SelectFormField>

              <PaymentMethodRows
                customerId={subscription.customerId}
                currency={subscription.currency}
                value={payment}
                onChange={patch => {
                  const dirty = { shouldDirty: true }
                  if (patch.cardEnabled !== undefined)
                    methods.setValue('cardEnabled', patch.cardEnabled, dirty)
                  if (patch.directDebitEnabled !== undefined)
                    methods.setValue('directDebitEnabled', patch.directDebitEnabled, dirty)
                  if ('bankAccountId' in patch)
                    methods.setValue('bankAccountId', patch.bankAccountId, dirty)
                }}
              />

              <SwitchFormField
                name="chargeAutomatically"
                control={methods.control}
                label="Charge automatically"
                description={
                  canChargeAutomatically
                    ? 'Automatically charge invoices when the customer has a payment method configured'
                    : 'Only available with Online payment methods'
                }
                disabled={!canChargeAutomatically}
              />

              <SwitchFormField
                name="autoAdvanceInvoices"
                control={methods.control}
                label="Auto-advance invoices"
                description="Automatically finalize draft invoices"
              />

              <InputFormField
                name="netTerms"
                control={methods.control}
                label="Net terms (days)"
                description="Number of days until invoice is due (0 = due on issue)"
                type="number"
                min={0}
                max={365}
                placeholder="0"
              />
            </SidePanelSection>

            <SidePanelSection title="On invoices">
              <TextareaFormField
                name="invoiceMemo"
                control={methods.control}
                label="Invoice memo"
                placeholder="Optional memo to include on invoices..."
                rows={2}
                maxLength={500}
              />

              <InputFormField
                name="purchaseOrder"
                control={methods.control}
                label="Purchase order"
                placeholder="PO-12345"
                maxLength={100}
              />

              <CustomPropertiesFields
                control={methods.control}
                entityType={CustomPropertyEntityType.SUBSCRIPTION}
              />
            </SidePanelSection>

            {resourceEditable && hasTypes && (
              <SidePanelSection title="Subscribed for">
                <SubscribedFor
                  customerId={subscription.customerId}
                  planName={subscription.planName}
                  value={resourceId}
                  onChange={setResourceId}
                />
              </SidePanelSection>
            )}
          </SidePanelBody>
          <SidePanelFooter>
            <SidePanelCancel />
            <Button
              variant="primary"
              size="sm"
              type="submit"
              data-panel-primary
              disabled={
                updateMutation.isPending ||
                (!methods.formState.isDirty && resourceId === subscription.resourceId)
              }
            >
              Save changes
            </Button>
          </SidePanelFooter>
        </form>
      </Form>
    </SidePanel>
  )
}
