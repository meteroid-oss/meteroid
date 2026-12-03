import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Form,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { toast } from 'sonner'

import {
  invoiceLanguageFromLocales,
  invoiceLanguageToLocales,
} from '@/components/InvoiceLanguageSelect'
import { OwnerField, useSaveOwner } from '@/features/customers/OwnerPicker'
import { CustomerFormFields } from '@/features/customers/form/CustomerFormFields'
import {
  parseCustomProperties,
  serializeCustomProperties,
} from '@/features/customproperties/CustomPropertiesFields'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { useZodForm } from '@/hooks/useZodForm'
import {
  customerName,
  editCustomerSchema,
  EditCustomerSchema,
  taxStatusFromProto,
  taxStatusToProto,
} from '@/lib/schemas/customers'
import { percentToRate, rateToPercent } from '@/lib/utils/numbers'
import {
  getCustomerById,
  listCustomers,
  updateCustomer,
} from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { Customer, CustomerType } from '@/rpc/api/customers/v1/models_pb'

type Props = {
  customer: Customer
  visible: boolean
  onCancel: () => void
}

/** Edit customer: the same panel as New customer, filled. */
export const EditCustomerPanel = ({ customer, visible, onCancel }: Props) => {
  const queryClient = useQueryClient()
  const isExpress = useIsExpressOrganization()
  const saveOwner = useSaveOwner()
  const savedOwner = customer.owner?.userId
  const [owner, setOwner] = useState(savedOwner)

  const updateCustomerMutation = useMutation(updateCustomer, {
    onSuccess: () => {
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getCustomerById,
          input: { id: customer.id },
          cardinality: 'finite',
        }),
      })

      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listCustomers.parent,
          cardinality: undefined,
        }),
      })
    },
  })

  const getDefaultValues = (): EditCustomerSchema => ({
    name: customer.name,
    customerType: customer.customerType === CustomerType.INDIVIDUAL ? 'INDIVIDUAL' : 'COMPANY',
    firstName: customer.firstName,
    lastName: customer.lastName,
    alias: customer.alias,
    email: customer.billingEmail,
    invoicingEmail: customer.invoicingEmails[0],
    phone: customer.phone,
    vatNumber: customer.vatNumber,
    legalNumber: customer.legalNumber,
    buyerReference: customer.buyerReference,
    electronicAddressScheme: customer.electronicAddress?.scheme,
    electronicAddress: customer.electronicAddress?.value,
    customTaxes:
      customer.customTaxes?.map(tax => ({
        taxCode: tax.taxCode,
        name: tax.name,
        rate: rateToPercent(tax.rate),
      })) ?? [],
    taxStatus: taxStatusFromProto(customer.taxStatus),
    exemptionReason: customer.exemptionReason,
    billingAddress: customer.billingAddress,
    shippingAddress: customer.shippingAddress,
    preferredLanguage: invoiceLanguageFromLocales(customer.preferredLocales),
    customProperties: parseCustomProperties(customer.customProperties),
  })

  const methods = useZodForm({
    mode: 'onChange',
    schema: editCustomerSchema,
    defaultValues: getDefaultValues(),
  })

  useEffect(() => {
    if (visible) {
      methods.reset(getDefaultValues())
      setOwner(savedOwner)
    }
  }, [visible, customer])

  const onSubmit = async (data: EditCustomerSchema) => {
    await updateCustomerMutation.mutateAsync({
      customer: {
        id: customer.id,
        name: customerName(data),
        customerType:
          data.customerType === 'INDIVIDUAL' ? CustomerType.INDIVIDUAL : CustomerType.COMPANY,
        firstName: data.customerType === 'INDIVIDUAL' ? data.firstName || undefined : undefined,
        lastName: data.customerType === 'INDIVIDUAL' ? data.lastName || undefined : undefined,
        alias: data.alias,
        billingEmail: data.email,
        invoicingEmails: data.invoicingEmail ? { emails: [data.invoicingEmail] } : undefined,
        phone: data.phone,
        vatNumber: data.vatNumber,
        legalNumber: data.legalNumber ?? '',
        buyerReference: data.buyerReference ?? '',
        electronicAddress: {
          scheme: data.electronicAddressScheme ?? '',
          value: data.electronicAddress ?? '',
        },
        customTaxes: {
          taxes: (data.customTaxes || []).map(tax => ({
            taxCode: tax.taxCode,
            name: tax.name,
            rate: percentToRate(tax.rate),
          })),
        },
        taxStatus: taxStatusToProto(data.taxStatus),
        exemptionReason: data.exemptionReason ?? '',
        billingAddress: data.billingAddress,
        shippingAddress: data.shippingAddress,
        preferredLocales: invoiceLanguageToLocales(data.preferredLanguage),
        customProperties: serializeCustomProperties(data.customProperties),
      },
    })
    if (!isExpress) await saveOwner(customer.id, savedOwner, owner)
    toast.success('Customer updated')
    onCancel()
  }

  const hasShippingAddress = Boolean(customer.shippingAddress?.address)

  const dirty = methods.formState.isDirty || owner !== savedOwner
  const submitting = methods.formState.isSubmitting

  return (
    <SidePanel open={visible} onOpenChange={open => !open && onCancel()} size="md" dirty={dirty}>
      <Form {...methods}>
        <form
          onSubmit={methods.handleSubmit(onSubmit)}
          className="flex min-h-0 w-full flex-1 flex-col"
        >
          <SidePanelHeader title={customer.name} />
          <SidePanelBody>
            {!isExpress && (
              <SidePanelSection title="Account">
                <OwnerField value={owner} onChange={setOwner} />
              </SidePanelSection>
            )}
            <CustomerFormFields
              control={methods.control}
              initialShowShippingAddress={hasShippingAddress}
            />
          </SidePanelBody>
          <SidePanelFooter>
            <SidePanelCancel />
            <Button
              variant="primary"
              size="sm"
              type="submit"
              data-panel-primary
              disabled={!dirty || submitting}
            >
              Save changes
            </Button>
          </SidePanelFooter>
        </form>
      </Form>
    </SidePanel>
  )
}
