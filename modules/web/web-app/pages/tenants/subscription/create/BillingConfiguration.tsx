import { skipToken } from '@connectrpc/connect-query'
import {
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Switch,
  Textarea,
  cn,
} from '@md/ui'
import { addDays, endOfMonth, format, getDate, getDaysInMonth } from 'date-fns'
import { useAtom } from 'jotai'
import { useEffect } from 'react'
import { useForm } from 'react-hook-form'

import { CustomPropertiesFields } from '@/features/customproperties/CustomPropertiesFields'
import { SettingsGroup, SettingsRow } from '@/features/pricing/lines/Island'
import { CONTAINER, SECTION_TITLE } from '@/features/pricing/lines/editorStyles'
import { CollapsibleItem } from '@/features/quotes/editor/CollapsibleItem'
import { useQuery } from '@/lib/connectrpc'
import { defaultNetTerms } from '@/lib/mapping/priceToSubscriptionFee'
import {
  CreateSubscriptionState,
  createSubscriptionAtom,
  effectiveSubscriptionPrices,
} from '@/pages/tenants/subscription/create/state'
import { useSubscriptionSale } from '@/pages/tenants/subscription/create/useSubscriptionSale'
import { listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { getCustomerById } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import { getInvoicingEntityProviders } from '@/rpc/api/invoicingentities/v1/invoicingentities-InvoicingEntitiesService_connectquery'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'

/** The prices the subscription will bill, from the plan, its component changes and add-ons. */
const useEffectivePrices = (state: CreateSubscriptionState) => {
  const planQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: state.planVersionId! },
    { enabled: !!state.planVersionId }
  )
  const sale = useSubscriptionSale(state)
  const addOnsQuery = useQuery(
    listAddOns,
    state.planVersionId
      ? { planVersionId: state.planVersionId, pagination: { perPage: 100, page: 0 } }
      : skipToken
  )
  const version = planQuery.data?.plan?.version
  if (!version || !sale.components || !sale.currency || !addOnsQuery.data) return undefined
  const addOnPrices = state.addOns.map(
    selected => addOnsQuery.data.addOns.find(a => a.id === selected.addOnId)?.price
  )
  return {
    prices: effectiveSubscriptionPrices(
      sale.components,
      state.components,
      addOnPrices,
      sale.currency
    ),
    planNetTerms: version.netTerms,
  }
}

/** The net terms the server applies when none are typed in; undefined while loading. */
export const useDefaultNetTerms = (state: CreateSubscriptionState) => {
  const effective = useEffectivePrices(state)
  return effective && defaultNetTerms(effective.prices, effective.planNetTerms)
}

/** The plan's net terms, as the field's placeholder: what applies while it is left empty. */
export const defaultTermsWords = (days: number) =>
  days === 0 ? 'Due on receipt (the plan’s)' : `${days} (the plan’s)`

const ordinal = (n: number) =>
  `${n}${n % 100 > 10 && n % 100 < 14 ? 'th' : ({ 1: 'st', 2: 'nd', 3: 'rd' }[n % 10] ?? 'th')}`

/** The day billing starts: the start, after the trial; none until the start is a date. */
export const billingStartOf = (state: CreateSubscriptionState, trialDays: number) =>
  state.activationCondition === ActivationCondition.ON_START
    ? addDays(state.startDate, trialDays)
    : undefined

/** What the billing cycle does, in words: the day each period starts, the first one prorated. */
const cycleText = (billingDay: 'FIRST' | 'SUB_START_DAY', start: Date | undefined) => {
  if (billingDay === 'SUB_START_DAY')
    return start
      ? `Each period starts on the day billing started: the ${ordinal(getDate(start))} of every month.`
      : 'Each period starts on the day billing starts.'
  if (!start || getDate(start) === 1) return 'Each period starts on the 1st of the month.'
  const days = getDaysInMonth(start) - getDate(start) + 1
  return `Each period starts on the 1st. The first, ${format(start, 'MMM d')} – ${format(endOfMonth(start), 'MMM d')}, is billed for ${days} of its days.`
}

/**
 * How the subscription bills: its cycle and terms, how it is paid, then (folded) what its invoices
 * carry. Always open: one frame, its groups under grey subheads.
 */
export const BillingConfiguration = ({
  trialDays,
  hasPhases,
}: {
  /** The trial's days: billing starts after them. */
  trialDays: number
  /** Phases change on renewals: the cycle stays on the start day. */
  hasPhases: boolean
}) => {
  const [state, setState] = useAtom(createSubscriptionAtom)
  const set = (patch: Partial<CreateSubscriptionState>) => setState(prev => ({ ...prev, ...patch }))

  const customerQuery = useQuery(
    getCustomerById,
    { id: state.customerId! },
    { enabled: !!state.customerId }
  )
  const invoicingEntityId = customerQuery.data?.customer?.invoicingEntityId
  const providersQuery = useQuery(
    getInvoicingEntityProviders,
    invoicingEntityId ? { id: invoicingEntityId } : skipToken
  )
  const hasOnlinePaymentProvider =
    !!providersQuery.data?.cardProvider || !!providersQuery.data?.directDebitProvider
  const isLoadingProviders = customerQuery.isLoading || providersQuery.isLoading
  const noProvider = !isLoadingProviders && !hasOnlinePaymentProvider
  const netTermsDefault = useDefaultNetTerms(state)

  const checkout = state.activationCondition === ActivationCondition.ON_CHECKOUT
  const offline =
    state.paymentMethodsType === 'bankTransfer' || state.paymentMethodsType === 'external'

  // Without an online provider: no checkout, nothing charged automatically.
  useEffect(() => {
    if (noProvider)
      setState(prev =>
        prev.activationCondition === ActivationCondition.ON_CHECKOUT || prev.chargeAutomatically
          ? {
              ...prev,
              activationCondition:
                prev.activationCondition === ActivationCondition.ON_CHECKOUT
                  ? ActivationCondition.ON_START
                  : prev.activationCondition,
              chargeAutomatically: false,
            }
          : prev
      )
  }, [noProvider, setState])
  // Checkout is paid online; bank transfer and external payment are never charged.
  useEffect(() => {
    if (checkout && state.paymentMethodsType !== 'online') set({ paymentMethodsType: 'online' })
    if (offline && state.chargeAutomatically) set({ chargeAutomatically: false })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [checkout, offline, state.paymentMethodsType, state.chargeAutomatically])
  // Phases change on renewals: the periods keep to the start day.
  useEffect(() => {
    if (hasPhases && state.billingDay === 'FIRST') set({ billingDay: 'SUB_START_DAY' })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hasPhases, state.billingDay])

  // Past invoices are skipped only for a start in the past, activated on it (a migration).
  const pastStart = state.startDate < new Date(new Date().setHours(0, 0, 0, 0))
  const onStart = state.activationCondition === ActivationCondition.ON_START
  useEffect(() => {
    if (state.skipPastInvoices && (!pastStart || !onStart)) set({ skipPastInvoices: false })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pastStart, onStart, state.skipPastInvoices])

  const start = billingStartOf(state, trialDays)
  const netTerms = state.netTerms ?? netTermsDefault?.netTerms
  const netHint =
    netTerms === undefined
      ? 'Days to pay each invoice.'
      : netTerms === 0
        ? 'Due on receipt.'
        : start
          ? `Days to pay each invoice. The one of ${format(start, 'MMM d')} is due ${format(addDays(start, netTerms), 'MMM d')}.`
          : `Days to pay each invoice: due ${netTerms} days after it is issued.`

  // The custom properties' fields are the form's own; their values go to the subscription.
  const propertiesForm = useForm({ defaultValues: { customProperties: state.customProperties } })
  useEffect(() => {
    const { unsubscribe } = propertiesForm.watch(values =>
      setState(prev => ({
        ...prev,
        customProperties: values.customProperties as Record<string, unknown> | undefined,
      }))
    )
    return unsubscribe
  }, [propertiesForm, setState])

  const invoicesSummary = [
    state.autoAdvanceInvoices ? 'Finalized automatically' : 'Reviewed before finalizing',
    state.purchaseOrder ? `PO ${state.purchaseOrder}` : 'no PO',
    state.invoiceMemo ? 'a memo' : 'no memo',
  ].join(' · ')

  return (
    <section className="flex flex-col gap-3">
      <h3 className={SECTION_TITLE}>Billing configuration</h3>
      <div className={cn(CONTAINER, 'px-3.5 py-1')}>
        <SettingsGroup title="Cycle and terms">
          <SettingsRow
            label="Billing cycle"
            hint={
              hasPhases
                ? 'Fixed while there are phases: they change on renewals.'
                : cycleText(state.billingDay, start)
            }
          >
            {hasPhases ? (
              <span className="block pt-1.5">On the start day</span>
            ) : (
              <Select
                value={state.billingDay}
                onValueChange={value => set({ billingDay: value as 'FIRST' | 'SUB_START_DAY' })}
              >
                <SelectTrigger aria-label="Billing cycle">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="SUB_START_DAY">Anniversary of the start date</SelectItem>
                  <SelectItem value="FIRST">1st of the month</SelectItem>
                </SelectContent>
              </Select>
            )}
          </SettingsRow>
          <SettingsRow label="Net terms" hint={netHint} htmlFor="netTerms">
            <div className="relative">
              <Input
                id="netTerms"
                inputMode="numeric"
                value={state.netTerms ?? ''}
                placeholder={netTermsDefault && defaultTermsWords(netTermsDefault.netTerms)}
                onChange={e => {
                  const days = e.target.value.replace(/\D/g, '')
                  set({ netTerms: days === '' ? undefined : Number(days) })
                }}
                className="pr-12"
              />
              {/* Empty, the plan's terms read in the placeholder: no unit beside them. */}
              {state.netTerms !== undefined && (
                <span className="pointer-events-none absolute right-2.5 top-1/2 -translate-y-1/2 text-xs text-muted-foreground">
                  days
                </span>
              )}
            </div>
          </SettingsRow>
          {pastStart && (
            <SettingsRow
              label="Skip past invoices"
              hint={
                !onStart
                  ? 'For migrations. Needs the start to be a date.'
                  : state.skipPastInvoices
                    ? 'Only future invoices are issued, with any fees in arrears for the current period.'
                    : 'Every period since the start date is invoiced, past ones included.'
              }
            >
              <div className="flex justify-end">
                <Switch
                  checked={state.skipPastInvoices}
                  disabled={!onStart}
                  onCheckedChange={skipPastInvoices => set({ skipPastInvoices })}
                  aria-label="Skip past invoices"
                />
              </div>
            </SettingsRow>
          )}
        </SettingsGroup>
        <SettingsGroup title="Payment">
          <SettingsRow
            label="Payment method"
            hint={
              checkout
                ? 'Online only: the customer pays at checkout.'
                : 'How the customer pays its invoices.'
            }
          >
            <Select
              value={state.paymentMethodsType}
              onValueChange={value =>
                set({ paymentMethodsType: value as CreateSubscriptionState['paymentMethodsType'] })
              }
            >
              <SelectTrigger aria-label="Payment method">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="online">Online (card, direct debit)</SelectItem>
                <SelectItem value="bankTransfer" disabled={checkout}>
                  Bank transfer
                </SelectItem>
                <SelectItem value="external" disabled={checkout}>
                  External
                </SelectItem>
              </SelectContent>
            </Select>
          </SettingsRow>
          <SettingsRow
            label="Collect payment automatically"
            hint={
              noProvider
                ? 'Needs a card or direct debit provider on the invoicing entity.'
                : offline
                  ? 'Not with bank transfer or external payment.'
                  : 'Charges the payment method when an invoice is finalized.'
            }
          >
            <div className="flex justify-end">
              <Switch
                checked={state.chargeAutomatically && !offline}
                disabled={noProvider || offline}
                onCheckedChange={chargeAutomatically => set({ chargeAutomatically })}
                aria-label="Collect payment automatically"
              />
            </div>
          </SettingsRow>
        </SettingsGroup>
      </div>

      <CollapsibleItem title="Invoices" summary={invoicesSummary}>
        <SettingsRow
          label="Finalize invoices automatically"
          hint="Off: you review and finalize each draft."
        >
          <div className="flex justify-end">
            <Switch
              checked={state.autoAdvanceInvoices}
              onCheckedChange={autoAdvanceInvoices => set({ autoAdvanceInvoices })}
              aria-label="Finalize invoices automatically"
            />
          </div>
        </SettingsRow>
        <SettingsRow
          label="Purchase order"
          hint="Shown on invoices and credit notes."
          htmlFor="purchaseOrder"
        >
          <Input
            id="purchaseOrder"
            placeholder="PO-123456"
            value={state.purchaseOrder ?? ''}
            onChange={e => set({ purchaseOrder: e.target.value || undefined })}
          />
        </SettingsRow>
        <SettingsRow label="Invoice memo" htmlFor="invoiceMemo" stacked>
          <Textarea
            id="invoiceMemo"
            rows={2}
            placeholder="A note printed on every invoice"
            value={state.invoiceMemo ?? ''}
            onChange={e => set({ invoiceMemo: e.target.value || undefined })}
          />
        </SettingsRow>
        <div className="pb-3 empty:hidden">
          <CustomPropertiesFields
            control={propertiesForm.control}
            entityType={CustomPropertyEntityType.SUBSCRIPTION}
            title={null}
          />
        </div>
      </CollapsibleItem>
    </section>
  )
}
