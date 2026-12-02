import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Badge,
  Button,
  Form,
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
  Modal,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Sheet,
  SheetContent,
  SheetFooter,
  SheetHeader,
  SheetTitle,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { useNavigate } from 'react-router'

import { Combobox } from '@/components/Combobox'
import ConfirmationModal from '@/components/ConfirmationModal'
import {
  INVOICE_LANGUAGE_DEFAULT,
  invoiceLanguageToLocales,
} from '@/components/InvoiceLanguageSelect'
import { InlineLoading } from '@/components/Loading'
import { Slot } from '@/edition'
import { OwnerField, useSaveOwner } from '@/features/customers/OwnerPicker'
import { CustomerFormFields } from '@/features/customers/form/CustomerFormFields'
import { serializeCustomProperties } from '@/features/customproperties/CustomPropertiesFields'
import { getCountryFlagEmoji } from '@/features/settings/utils'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { schemas } from '@/lib/schemas'
import { CreateCustomerSchema, customerName, taxStatusToProto } from '@/lib/schemas/customers'
import { percentToRate } from '@/lib/utils/numbers'
import {
  createCustomer,
  listCustomers,
} from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { CustomerType } from '@/rpc/api/customers/v1/models_pb'
import { listInvoicingEntities } from '@/rpc/api/invoicingentities/v1/invoicingentities-InvoicingEntitiesService_connectquery'
import { listTenantCurrencies } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

interface CustomersCreatePanelProps {
  visible: boolean
  closePanel: () => void
}

export const CustomersCreatePanel = ({ visible, closePanel }: CustomersCreatePanelProps) => {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const [isClosingPanel, setIsClosingPanel] = useState(false)
  const isExpress = useIsExpressOrganization()
  const saveOwner = useSaveOwner()
  const [owner, setOwner] = useState<string>()

  const createCustomerMut = useMutation(createCustomer, {
    onSuccess: async () => {
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listCustomers.parent,
          cardinality: undefined,
        }),
      })
    },
  })

  const activeCurrenciesQuery = useQuery(listTenantCurrencies)
  const activeCurrencies = activeCurrenciesQuery.data?.currencies ?? []

  const listInvoicingEntitiesQuery = useQuery(listInvoicingEntities)

  const methods = useZodForm({
    schema: schemas.customers.createCustomerSchema,
    defaultValues: {
      customTaxes: [],
      taxStatus: 'TAXABLE',
      preferredLanguage: INVOICE_LANGUAGE_DEFAULT,
      customerType: 'COMPANY',
    },
  })

  // Set default invoicing entity when loaded
  const { setValue } = methods
  useEffect(() => {
    if (listInvoicingEntitiesQuery.data?.entities) {
      const defaultEntity = listInvoicingEntitiesQuery.data.entities.find(
        entity => entity.isDefault
      )
      if (defaultEntity) {
        setValue('invoicingEntity', defaultEntity.id)
      }
    }
  }, [listInvoicingEntitiesQuery.data?.entities, setValue])

  const safeClosePanel = () => {
    const isDirty = methods.formState.isDirty
    if (isDirty || owner) {
      setIsClosingPanel(true)
    } else {
      methods.reset()
      closePanel()
    }
  }

  const handleConfirmClose = () => {
    setIsClosingPanel(false)
    methods.reset()
    setOwner(undefined)
    closePanel()
  }

  const onSubmit = async (values: CreateCustomerSchema) => {
    const res = await createCustomerMut.mutateAsync({
      data: {
        name: customerName(values),
        customerType:
          values.customerType === 'INDIVIDUAL' ? CustomerType.INDIVIDUAL : CustomerType.COMPANY,
        firstName: values.customerType === 'INDIVIDUAL' ? values.firstName || undefined : undefined,
        lastName: values.customerType === 'INDIVIDUAL' ? values.lastName || undefined : undefined,
        alias: values.alias || undefined,
        billingEmail: values.email || undefined,
        invoicingEmails: values.invoicingEmail ? [values.invoicingEmail] : [],
        phone: values.phone || undefined,
        currency: values.currency || undefined,
        invoicingEntityId: values.invoicingEntity,
        vatNumber: values.vatNumber || undefined,
        legalNumber: values.legalNumber || undefined,
        buyerReference: values.buyerReference || undefined,
        electronicAddress:
          values.electronicAddressScheme || values.electronicAddress
            ? {
                scheme: values.electronicAddressScheme ?? '',
                value: values.electronicAddress ?? '',
              }
            : undefined,
        customTaxes: (values.customTaxes || []).map(tax => ({
          taxCode: tax.taxCode,
          name: tax.name,
          rate: percentToRate(tax.rate),
        })),
        taxStatus: taxStatusToProto(values.taxStatus),
        exemptionReason: values.exemptionReason || undefined,
        billingAddress: values.billingAddress,
        shippingAddress: values.shippingAddress,
        connectedAccountId: values.connectedAccountId || undefined,
        preferredLocales: invoiceLanguageToLocales(values.preferredLanguage),
        customProperties: serializeCustomProperties(values.customProperties),
      },
      subscribeToSignupPlan: Boolean(values.signupProductFamilyId),
      signupProductFamilyId: values.signupProductFamilyId,
    })
    if (res.customer?.id) {
      if (!isExpress) await saveOwner(res.customer.id, undefined, owner)
      setOwner(undefined)
      navigate(`./${res.customer.id}`)
    }
  }

  const isLoading = activeCurrenciesQuery.isLoading || listInvoicingEntitiesQuery.isLoading

  return (
    <>
      <Sheet open={visible} onOpenChange={safeClosePanel}>
        <SheetContent size="medium" side="right" className="p-0">
          <Form {...methods}>
            <form
              onSubmit={methods.handleSubmit(onSubmit)}
              className="flex h-full min-h-0 w-full flex-col"
            >
              <SheetHeader className="pl-6 pr-14 pt-4 pb-2">
                <SheetTitle>Create customer</SheetTitle>
              </SheetHeader>

              <div className="relative min-h-0 flex-1 overflow-y-auto">
                <div className="space-y-6 px-6 pt-2 pb-6">
                  {isLoading ? (
                    <InlineLoading />
                  ) : (
                    <>
                      {/* Invoicing Entity & Currency - only shown on create */}
                      <div className="space-y-4">
                        <h3 className="text-base leading-5 font-medium">Account settings</h3>
                        <FormField
                          control={methods.control}
                          name="invoicingEntity"
                          render={({ field }) => (
                            <FormItem>
                              <FormLabel>Invoicing entity</FormLabel>
                              <Combobox
                                placeholder="Select invoicing entity..."
                                value={field.value}
                                onChange={field.onChange}
                                options={
                                  listInvoicingEntitiesQuery.data?.entities?.map(entity => ({
                                    label: (
                                      <div className="flex flex-row w-full">
                                        <div className="pr-2">
                                          {getCountryFlagEmoji(entity.country)}
                                        </div>
                                        <div>{entity.legalName}</div>
                                        <div className="grow" />
                                        {entity.isDefault && (
                                          <Badge variant="default" size="sm">
                                            Default
                                          </Badge>
                                        )}
                                      </div>
                                    ),
                                    value: entity.id,
                                  })) ?? []
                                }
                              />
                              <FormMessage />
                            </FormItem>
                          )}
                        />
                        <FormField
                          control={methods.control}
                          name="currency"
                          render={({ field }) => (
                            <FormItem>
                              <FormLabel>Account currency</FormLabel>
                              <Select onValueChange={field.onChange} defaultValue={field.value}>
                                <FormControl>
                                  <SelectTrigger>
                                    <SelectValue placeholder="Select a currency" />
                                  </SelectTrigger>
                                </FormControl>
                                <SelectContent>
                                  {activeCurrencies.map((a, i) => (
                                    <SelectItem value={a} key={`item` + i}>
                                      {a}
                                    </SelectItem>
                                  ))}
                                </SelectContent>
                              </Select>
                              <FormDescription>
                                Optional. Set by the first subscription, invoice or wallet credit,
                                then fixed once the customer is billed.
                              </FormDescription>
                              <FormMessage />
                            </FormItem>
                          )}
                        />
                        <Slot name="customerCreate.fields" control={methods.control} />
                        {!isExpress && <OwnerField value={owner} onChange={setOwner} />}
                      </div>

                      {/* Shared customer form fields */}
                      <CustomerFormFields control={methods.control} />
                    </>
                  )}
                </div>
              </div>

              <SheetFooter className="border-t border-foreground/10 px-4 py-3">
                <Button variant="secondary" size="sm" type="reset" onClick={safeClosePanel}>
                  Cancel
                </Button>
                <Button variant="primary" size="sm" type="submit">
                  Create customer
                </Button>
              </SheetFooter>
            </form>
          </Form>
        </SheetContent>
      </Sheet>

      <ConfirmationModal
        visible={isClosingPanel}
        header="Confirm to close"
        buttonLabel="Confirm"
        onSelectCancel={() => setIsClosingPanel(false)}
        onSelectConfirm={handleConfirmClose}
      >
        <Modal.Content>
          <p className="py-4 text-sm text-muted-foreground">
            There are unsaved changes. Are you sure you want to close the panel? Your changes will
            be lost.
          </p>
        </Modal.Content>
      </ConfirmationModal>
    </>
  )
}
