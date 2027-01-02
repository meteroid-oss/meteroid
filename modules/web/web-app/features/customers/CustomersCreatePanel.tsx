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
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { useWatch } from 'react-hook-form'
import { useNavigate } from 'react-router'

import { Combobox } from '@/components/Combobox'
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
import { useBasePath } from '@/hooks/useBasePath'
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

const NO_CURRENCY = '__none__'

export const CustomersCreatePanel = ({ visible, closePanel }: CustomersCreatePanelProps) => {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const basePath = useBasePath()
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

  // The customer starts with its invoicing entity's timezone, editable before it is created.
  const selectedEntityId = useWatch({ control: methods.control, name: 'invoicingEntity' })
  useEffect(() => {
    const entity = listInvoicingEntitiesQuery.data?.entities?.find(e => e.id === selectedEntityId)
    if (entity) {
      setValue('timezone', entity.timezone || 'UTC')
    }
  }, [selectedEntityId, listInvoicingEntitiesQuery.data?.entities, setValue])

  // Closing (asked first by the panel when there are changes) starts the next one afresh.
  const close = () => {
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
        timezone: values.timezone || undefined,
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
      navigate(`${basePath}/customers/${res.customer.id}`)
    }
  }

  const isLoading = activeCurrenciesQuery.isLoading || listInvoicingEntitiesQuery.isLoading

  return (
    <>
      <SidePanel
        open={visible}
        onOpenChange={open => !open && close()}
        size="md"
        dirty={methods.formState.isDirty || !!owner}
      >
        <Form {...methods}>
          <form
            onSubmit={methods.handleSubmit(onSubmit)}
            className="flex min-h-0 w-full flex-1 flex-col"
          >
            <SidePanelHeader title="New customer" />
            <SidePanelBody>
              {isLoading ? (
                <InlineLoading />
              ) : (
                <>
                  {/* Invoicing Entity & Currency - only shown on create */}
                  <SidePanelSection title="Account">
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
                          <Select
                            value={field.value || NO_CURRENCY}
                            onValueChange={value =>
                              field.onChange(value === NO_CURRENCY ? undefined : value)
                            }
                          >
                            <FormControl>
                              <SelectTrigger>
                                <SelectValue />
                              </SelectTrigger>
                            </FormControl>
                            <SelectContent>
                              <SelectItem value={NO_CURRENCY}>None</SelectItem>
                              {activeCurrencies.map((a, i) => (
                                <SelectItem value={a} key={`item` + i}>
                                  {a}
                                </SelectItem>
                              ))}
                            </SelectContent>
                          </Select>
                          <FormDescription>
                            Optional. Set when the customer is first billed.
                          </FormDescription>
                          <FormMessage />
                        </FormItem>
                      )}
                    />
                    <Slot name="customerCreate.fields" control={methods.control} />
                    {!isExpress && <OwnerField value={owner} onChange={setOwner} />}
                  </SidePanelSection>

                  {/* Shared customer form fields */}
                  <CustomerFormFields control={methods.control} />
                </>
              )}
            </SidePanelBody>
            <SidePanelFooter>
              <SidePanelCancel />
              <Button
                variant="primary"
                size="sm"
                type="submit"
                data-panel-primary
                disabled={methods.formState.isSubmitting}
              >
                Create customer
              </Button>
            </SidePanelFooter>
          </form>
        </Form>
      </SidePanel>
    </>
  )
}
