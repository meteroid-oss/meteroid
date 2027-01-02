import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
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
  DatePicker,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Form,
  GenericFormField,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Switch,
  Textarea,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  cn,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { differenceInCalendarDays } from 'date-fns'
import { MoreVertical, Package, PanelRight, Plus, Ticket, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useFieldArray } from 'react-hook-form'
import { Link, useNavigate, useSearchParams } from 'react-router'
import { toast } from 'sonner'
import { z } from 'zod'

import { UncontrolledPriceInput } from '@/components/form/PriceInput'
import { CustomerSelect } from '@/features/customers/CustomerSelect'
import {
  CustomPropertiesFields,
  serializeCustomProperties,
} from '@/features/customproperties/CustomPropertiesFields'
import {
  Island,
  IslandFoot,
  IslandRow,
  SettingsGroup,
  SettingsRow,
} from '@/features/pricing/lines/Island'
import {
  ADD_BUTTON,
  CONTAINER,
  QUIET_BUTTON,
  ROW_MENU,
  SECTION_TITLE,
} from '@/features/pricing/lines/editorStyles'
import { useBasePath } from '@/hooks/useBasePath'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { mapDatev2 } from '@/lib/mapping'
import { schemas } from '@/lib/schemas'
import { customerToday } from '@/lib/utils/customerDay'
import { dayToPickerDate } from '@/lib/utils/date'
import { formatCurrencyNoRounding, formatMajor, percentToRate } from '@/lib/utils/numbers'
import { getCustomerById } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import {
  createInvoice,
  listInvoices,
} from '@/rpc/api/invoices/v1/invoices-InvoicesService_connectquery'
import { getInvoicingEntity } from '@/rpc/api/invoicingentities/v1/invoicingentities-InvoicingEntitiesService_connectquery'
import { listTenantCurrencies } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

import { InvoiceCreateRail } from './create/InvoiceCreateRail'
import { LineItemDialog } from './create/LineItemDialog'
import { lineAmount } from './create/draftTotals'

import type { RailTab } from './create/InvoiceCreateRail'
import type { ReactNode } from 'react'

type CreateInvoiceForm = ReturnType<typeof useZodForm<typeof schemas.invoices.createInvoiceSchema>>

const shortDate = (date: Date) =>
  date.toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: 'numeric' })

/** One block of the editor: a 15px title, then its content; a hairline under it. */
const EditorSection = ({
  title,
  aside,
  children,
}: {
  title?: ReactNode
  aside?: ReactNode
  children: ReactNode
}) => (
  <section className="flex flex-col gap-3 border-b-[0.5px] border-foreground/13 py-8 last:border-b-0">
    {(title || aside) && (
      <div className="flex min-h-7 items-center justify-between gap-4">
        <h2 className={cn(SECTION_TITLE, 'min-w-0 flex-1')}>{title}</h2>
        {aside && <div className="flex shrink-0 items-center gap-2">{aside}</div>}
      </div>
    )}
    {children}
  </section>
)

/**
 * The invoice's lines as an island: each line's name over its period and tax, its quantity and
 * price, its amount and its ⋮ (edit, duplicate, remove); a line is added in a dialog. Then its
 * discount, as a row of its own once added.
 */
const InvoiceLines = ({
  methods,
  currency,
  timeZone,
}: {
  methods: CreateInvoiceForm
  currency: string
  /** The customer's, whose today a new line starts on. */
  timeZone?: string
}) => {
  const { fields, append, remove, update, insert } = useFieldArray({
    control: methods.control,
    name: 'lines',
  })
  const taxInclusive = methods.watch('taxInclusive') ?? false
  const discount = methods.watch('discount') ?? 0
  const [dialog, setDialog] = useState<{ index?: number } | null>(null)
  // The discount's row stays once added, even at 0, until removed.
  const [discountShown, setDiscountShown] = useState(discount > 0)
  const linesError = methods.formState.errors.lines?.message

  const addButton = (
    <Button
      type="button"
      variant="secondary"
      size="sm"
      hasIcon
      className={ADD_BUTTON}
      onClick={() => setDialog({})}
    >
      <Plus size={14} />
      Add line
    </Button>
  )

  return (
    <>
      <Island>
        {fields.length === 0 ? (
          <div className="flex flex-col items-center gap-3 px-4 py-8 text-center">
            <span className="text-[13px] text-muted-foreground">
              No lines yet: add what this invoice bills.
            </span>
            {addButton}
          </div>
        ) : (
          <>
            {fields.map((line, index) => (
              <IslandRow
                key={line.id}
                icon={<Package />}
                title={line.product}
                meta={[
                  line.startDate && line.endDate
                    ? `${shortDate(line.startDate)} – ${shortDate(line.endDate)}`
                    : undefined,
                  `${line.taxRate || 0}% tax`,
                ]
                  .filter(Boolean)
                  .join(' · ')}
              >
                <span className="text-muted-foreground">
                  {line.quantity} × {formatCurrencyNoRounding(line.unitPrice, currency)}
                </span>
                <span className="min-w-[88px] text-right font-medium">
                  {formatMajor(lineAmount(line), currency)}
                </span>
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <button
                      type="button"
                      aria-label={`Actions for ${line.product}`}
                      className={ROW_MENU}
                    >
                      <MoreVertical size={14} />
                    </button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    <DropdownMenuItem onSelect={() => setDialog({ index })}>Edit</DropdownMenuItem>
                    <DropdownMenuItem
                      onSelect={() => {
                        const { id: _id, ...copy } = line
                        insert(index + 1, copy)
                      }}
                    >
                      Duplicate
                    </DropdownMenuItem>
                    <DropdownMenuItem
                      className="text-destructive focus:text-destructive"
                      onSelect={() => remove(index)}
                    >
                      Remove
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </IslandRow>
            ))}
            <IslandFoot>{addButton}</IslandFoot>
          </>
        )}
      </Island>
      {linesError && <p className="text-xs font-medium text-destructive">{linesError}</p>}

      {discountShown ? (
        <Island>
          <IslandRow
            icon={<Ticket />}
            title="Discount"
            meta={
              taxInclusive
                ? 'A fixed amount off the tax-included total'
                : 'A fixed amount off the subtotal, before tax'
            }
          >
            <GenericFormField
              control={methods.control}
              name="discount"
              render={({ field }) => (
                <UncontrolledPriceInput
                  {...field}
                  aria-label="Discount"
                  currency={currency}
                  showCurrency={false}
                  className="w-[132px]"
                  step="0.1"
                  onChange={e => field.onChange(Number(e.target.value) || 0)}
                  autoComplete="off"
                />
              )}
            />
            <button
              type="button"
              aria-label="Remove the discount"
              title="Remove"
              className={ROW_MENU}
              onClick={() => {
                methods.setValue('discount', 0)
                setDiscountShown(false)
              }}
            >
              <X size={14} />
            </button>
          </IslandRow>
        </Island>
      ) : (
        <div className="-ml-2 flex">
          <Button
            type="button"
            variant="secondary"
            size="sm"
            hasIcon
            className={QUIET_BUTTON}
            onClick={() => setDiscountShown(true)}
          >
            <Plus size={14} />
            Discount
          </Button>
        </div>
      )}

      <LineItemDialog
        open={dialog !== null}
        onClose={() => setDialog(null)}
        onSave={item => {
          if (dialog?.index !== undefined) update(dialog.index, item)
          else append(item)
        }}
        currency={currency}
        taxInclusive={taxInclusive}
        timeZone={timeZone}
        initial={dialog?.index !== undefined ? fields[dialog.index] : undefined}
      />
    </>
  )
}

export const InvoiceCreate = () => {
  // make taxRate a number instead of text and prepopulate it with customer tax (see TaxEngine and expose it in grpc api)
  const navigate = useNavigate()
  const basePath = useBasePath()
  const queryClient = useQueryClient()
  const [searchParams] = useSearchParams()
  const [railOpen, setRailOpen] = useState(true)
  const [railTab, setRailTab] = useState<RailTab>('preview')

  const activeCurrenciesQuery = useQuery(listTenantCurrencies)
  const activeCurrencies = activeCurrenciesQuery.data?.currencies ?? []

  const customerIdFromQuery = searchParams.get('customerId')

  // The invoice date defaults to the customer's today, set once the customer has loaded.
  const defaultValues = {
    lines: [],
    discount: 0,
    taxInclusive: false,
    ...(customerIdFromQuery && customerIdFromQuery.trim() !== ''
      ? { customerId: customerIdFromQuery }
      : {}),
  }

  const methods = useZodForm({
    schema: schemas.invoices.createInvoiceSchema,
    defaultValues: defaultValues,
  })

  const watchedCustomerId = methods.watch('customerId')
  const watchedInvoiceDate = methods.watch('invoiceDate')
  const currency = methods.watch('currency') || 'USD'

  const prevCustomerIdRef = useRef(watchedCustomerId)
  const [showConfirmDialog, setShowConfirmDialog] = useState(false)
  const [pendingCustomerId, setPendingCustomerId] = useState<string | null>(null)

  const handleCustomerChange = (newCustomerId: string) => {
    const currentCustomerId = methods.getValues('customerId')
    const currentCurrency = methods.getValues('currency')
    const currentDueDate = methods.getValues('dueDate')

    // If no customer is selected yet, or if no dependent fields are filled, just change directly
    if (!currentCustomerId || (!currentCurrency && !currentDueDate)) {
      methods.setValue('customerId', newCustomerId)
      return
    }

    // Show confirmation dialog
    setPendingCustomerId(newCustomerId)
    setShowConfirmDialog(true)
  }

  const confirmCustomerChange = () => {
    if (pendingCustomerId) {
      methods.setValue('customerId', pendingCustomerId)
      setPendingCustomerId(null)
    }
    setShowConfirmDialog(false)
  }

  const cancelCustomerChange = () => {
    setPendingCustomerId(null)
    setShowConfirmDialog(false)
  }

  const onSubmit = async (data: z.infer<typeof schemas.invoices.createInvoiceSchema>) => {
    try {
      const res = await createInvoiceMutation.mutateAsync({
        invoice: {
          customerId: data.customerId,
          invoiceDate: mapDatev2(data.invoiceDate),
          dueDate: data.dueDate ? mapDatev2(data.dueDate) : undefined,
          currency: data.currency,
          purchaseOrder: data.purchaseOrder,
          memo: data.memo || undefined,
          reference: data.reference || undefined,
          discount: data.discount ? data.discount.toString() : undefined,
          taxInclusive: data.taxInclusive ?? false,
          lineItems: data.lines?.map(line => ({
            product: line.product,
            startDate: mapDatev2(line.startDate),
            endDate: mapDatev2(line.endDate),
            quantity: line.quantity.toString(),
            unitPrice: line.unitPrice.toString(),
            taxRate: percentToRate(line.taxRate || 0),
          })),
          customProperties: serializeCustomProperties(data.customProperties),
        },
      })
      toast.success('Invoice created')
      navigate(`${basePath}/invoices/${res.invoice?.id}`)
    } catch (error) {
      toast.error('Failed to create invoice')
      console.error(error)
    }
  }

  const customerQuery = useQuery(
    getCustomerById,
    {
      id: watchedCustomerId ?? '',
    },
    { enabled: Boolean(watchedCustomerId) }
  )

  const invoicingEntityQuery = useQuery(
    getInvoicingEntity,
    {
      id: customerQuery.data?.customer?.invoicingEntityId ?? '',
    },
    { enabled: Boolean(customerQuery.data?.customer?.invoicingEntityId) }
  )
  const netTerms = invoicingEntityQuery.data?.entity?.netTerms
  const watchedDueDate = methods.watch('dueDate')
  const statedNetTerms =
    watchedInvoiceDate && watchedDueDate
      ? differenceInCalendarDays(watchedDueDate, watchedInvoiceDate)
      : undefined

  useEffect(() => {
    if (watchedInvoiceDate && invoicingEntityQuery.data?.entity?.netTerms) {
      const netTerms = invoicingEntityQuery.data.entity.netTerms
      const dueDate = new Date(watchedInvoiceDate)
      dueDate.setDate(dueDate.getDate() + netTerms)
      methods.setValue('dueDate', dueDate)
    }

    // Auto-set currency when customer changes or when customer is initially loaded from query param
    if (
      customerQuery.data?.customer?.currency &&
      (watchedCustomerId !== prevCustomerIdRef.current || !methods.getValues('currency'))
    ) {
      methods.setValue('currency', customerQuery.data.customer.currency)
      prevCustomerIdRef.current = watchedCustomerId
    }
  }, [
    watchedInvoiceDate,
    watchedCustomerId,
    customerQuery.data?.customer?.invoicingEntityId,
    customerQuery.data?.customer?.currency,
    invoicingEntityQuery.data?.entity?.netTerms,
  ])

  const createInvoiceMutation = useMutation(createInvoice, {
    onSuccess: async () => {
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listInvoices.parent,
          cardinality: undefined,
        }),
      })
    },
  })

  const customerCurrency = customerQuery.data?.customer?.currency

  const loadedCustomer = customerQuery.data?.customer
  const customerTodayDay = loadedCustomer ? customerToday(loadedCustomer.timezone) : undefined
  useEffect(() => {
    if (customerTodayDay && !methods.getFieldState('invoiceDate').isDirty) {
      methods.setValue('invoiceDate', dayToPickerDate(customerTodayDay))
    }
  }, [customerTodayDay])

  return (
    <Form {...methods}>
      <form onSubmit={methods.handleSubmit(onSubmit)} className="contents">
        {/* Over the whole window, as the other editors: the page scrolls as one, its bar and the
            side pane held in place. */}
        <div className="fixed inset-0 z-40 flex flex-col overflow-y-auto bg-background text-[13px]">
          <header className="sticky top-0 z-30 flex h-12 shrink-0 items-center justify-between gap-3 border-b border-border bg-background px-3">
            <div className="flex min-w-0 items-center gap-3">
              <Tooltip>
                <TooltipTrigger asChild>
                  <Link
                    to={`${basePath}/invoices`}
                    aria-label="Close"
                    className="flex size-7 shrink-0 items-center justify-center rounded-[4px] text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
                  >
                    <X className="h-4 w-4" />
                  </Link>
                </TooltipTrigger>
                <TooltipContent side="bottom">Close</TooltipContent>
              </Tooltip>
              <span aria-hidden className="h-4 w-px shrink-0 bg-border" />
              <h1 className="truncate text-[13px] font-medium text-foreground">New invoice</h1>
            </div>
            <div className="flex items-center gap-2">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                hasIcon
                aria-pressed={railOpen}
                onClick={() => setRailOpen(open => !open)}
                className="hidden min-[1060px]:inline-flex [&_svg]:text-muted-foreground"
              >
                <PanelRight size={14} />
                {railOpen ? 'Hide panel' : 'Show panel'}
              </Button>
            </div>
          </header>

          <div className="flex flex-1 flex-col min-[1060px]:flex-row min-[1060px]:items-start">
            <div className="min-w-0 flex-1 px-4 sm:px-[max(16px,3vw)]">
              <div className="mx-auto flex w-full max-w-[720px] flex-col">
                <EditorSection>
                  <GenericFormField
                    control={methods.control}
                    layout="vertical"
                    label="Customer"
                    name="customerId"
                    render={({ field }) => (
                      <CustomerSelect
                        value={field.value}
                        onChange={handleCustomerChange}
                        variant="card"
                        placeholder="Select a customer…"
                      />
                    )}
                  />
                </EditorSection>

                <EditorSection title="Line items">
                  <InvoiceLines
                    methods={methods}
                    currency={currency}
                    timeZone={loadedCustomer?.timezone}
                  />
                </EditorSection>

                <EditorSection title="Invoice details">
                  <div className={cn(CONTAINER, 'px-3.5 py-1')}>
                    <SettingsGroup title="Dates">
                      <SettingsRow label="Invoice date">
                        <GenericFormField
                          control={methods.control}
                          name="invoiceDate"
                          render={({ field }) => (
                            <DatePicker
                              mode="single"
                              captionLayout="dropdown"
                              className="w-full"
                              date={field.value}
                              onSelect={field.onChange}
                            />
                          )}
                        />
                      </SettingsRow>
                      <SettingsRow
                        label="Due date"
                        hint={
                          statedNetTerms === undefined
                            ? netTerms
                              ? `Net ${netTerms} days, the invoicing entity’s terms.`
                              : 'Optional.'
                            : statedNetTerms < 0
                              ? 'Pick a due date on or after the invoice date.'
                              : statedNetTerms === 0
                                ? 'Due on receipt.'
                                : statedNetTerms === netTerms
                                  ? `Net ${statedNetTerms} days, the invoicing entity’s terms.`
                                  : `Net ${statedNetTerms} days on the invoice.`
                        }
                      >
                        <GenericFormField
                          control={methods.control}
                          name="dueDate"
                          render={({ field }) => (
                            <DatePicker
                              mode="single"
                              captionLayout="dropdown"
                              className="w-full"
                              date={field.value}
                              onSelect={field.onChange}
                            />
                          )}
                        />
                      </SettingsRow>
                    </SettingsGroup>
                    <SettingsGroup title="Pricing">
                      <SettingsRow
                        label="Currency"
                        hint={
                          customerCurrency && customerCurrency === methods.watch('currency')
                            ? 'The customer’s currency.'
                            : undefined
                        }
                      >
                        <GenericFormField
                          control={methods.control}
                          name="currency"
                          render={({ field }) => (
                            <Select onValueChange={field.onChange} value={field.value}>
                              <SelectTrigger aria-label="Currency">
                                <SelectValue placeholder="Select a currency" />
                              </SelectTrigger>
                              <SelectContent>
                                {activeCurrencies.map((a, i) => (
                                  <SelectItem value={a} key={`item` + i}>
                                    {a}
                                  </SelectItem>
                                ))}
                              </SelectContent>
                            </Select>
                          )}
                        />
                      </SettingsRow>
                      <SettingsRow
                        label="Prices include tax"
                        hint="Line prices and the discount are entered tax-included; the tax is carved out of them instead of being added on top."
                      >
                        <GenericFormField
                          control={methods.control}
                          name="taxInclusive"
                          render={({ field }) => (
                            <div className="flex justify-end">
                              <Switch
                                checked={field.value ?? false}
                                onCheckedChange={field.onChange}
                                aria-label="Prices include tax"
                              />
                            </div>
                          )}
                        />
                      </SettingsRow>
                    </SettingsGroup>
                    <SettingsGroup title="On the invoice">
                      <SettingsRow label="Purchase order" htmlFor="invoice-po">
                        <GenericFormField
                          control={methods.control}
                          name="purchaseOrder"
                          render={({ field }) => (
                            <Input
                              {...field}
                              id="invoice-po"
                              placeholder="Order № (optional)"
                              autoComplete="off"
                            />
                          )}
                        />
                      </SettingsRow>
                      <SettingsRow label="Reference" htmlFor="invoice-reference">
                        <GenericFormField
                          control={methods.control}
                          name="reference"
                          render={({ field }) => (
                            <Input
                              {...field}
                              id="invoice-reference"
                              placeholder="Reference (optional)"
                              autoComplete="off"
                            />
                          )}
                        />
                      </SettingsRow>
                      <SettingsRow label="Memo" htmlFor="invoice-memo" stacked>
                        <GenericFormField
                          control={methods.control}
                          name="memo"
                          render={({ field }) => (
                            <Textarea
                              {...field}
                              id="invoice-memo"
                              placeholder="Notes (optional)"
                              rows={2}
                            />
                          )}
                        />
                      </SettingsRow>
                    </SettingsGroup>
                    {/* Empty, and so hidden, when invoices have no custom properties. */}
                    <div className="border-t-[0.5px] border-foreground/[0.08] py-3 empty:hidden">
                      <CustomPropertiesFields
                        control={methods.control}
                        entityType={CustomPropertyEntityType.INVOICE}
                        layout="horizontal"
                        title="Custom properties"
                        titleClassName="text-xs font-normal text-muted-foreground"
                      />
                    </div>
                  </div>
                </EditorSection>

                {/* The form's one action, held to the window's bottom as the quote editor's. */}
                <div className="sticky bottom-0 z-20 -mt-px flex items-center justify-end gap-3 border-t-[0.5px] border-foreground/13 bg-background py-3">
                  <Button variant="secondary" size="sm" asChild>
                    <Link to={`${basePath}/invoices`}>Cancel</Link>
                  </Button>
                  <Button
                    type="submit"
                    variant="primary"
                    size="sm"
                    disabled={createInvoiceMutation.isPending}
                  >
                    {createInvoiceMutation.isPending ? 'Creating…' : 'Create invoice'}
                  </Button>
                </div>
              </div>
            </div>

            {railOpen && (
              <aside
                aria-label="Summary and preview"
                className={cn(
                  'flex shrink-0 flex-col gap-5 border-t border-border bg-[hsl(240_4.8%_97.6%)] px-6 py-7 dark:bg-black/[0.18]',
                  'min-[1060px]:sticky min-[1060px]:top-12 min-[1060px]:h-[calc(100vh-48px)] min-[1060px]:w-[max(400px,33vw)] min-[1060px]:overflow-auto min-[1060px]:border-l min-[1060px]:border-t-0'
                )}
              >
                <InvoiceCreateRail methods={methods} tab={railTab} onTabChange={setRailTab} />
              </aside>
            )}
          </div>
        </div>
      </form>

      <AlertDialog open={showConfirmDialog} onOpenChange={setShowConfirmDialog}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Confirm Customer Change</AlertDialogTitle>
            <AlertDialogDescription>
              Changing the customer will reset the currency and due date to match the new
              customer&apos;s settings. Are you sure you want to continue?
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel onClick={cancelCustomerChange}>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={confirmCustomerChange}>Continue</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Form>
  )
}
