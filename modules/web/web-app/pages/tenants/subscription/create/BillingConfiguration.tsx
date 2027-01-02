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
import { addDays, format } from 'date-fns'
import { useAtom } from 'jotai'
import { useEffect } from 'react'
import { useForm } from 'react-hook-form'

import { Slot } from '@/edition'
import { CustomPropertiesFields } from '@/features/customproperties/CustomPropertiesFields'
import { SettingsGroup, SettingsRow } from '@/features/pricing/lines/Island'
import { CONTAINER, SECTION_TITLE } from '@/features/pricing/lines/editorStyles'
import { CollapsibleItem } from '@/features/quotes/editor/CollapsibleItem'
import { BILLING_DAYS, billingDayLabel } from '@/features/quotes/editor/quoteLabels'
import { PaymentMethodRows } from '@/features/subscriptions/PaymentMethodRows'
import { useQuery } from '@/lib/connectrpc'
import { mapDatev2 } from '@/lib/mapping'
import { defaultNetTerms } from '@/lib/mapping/priceToSubscriptionFee'
import { customerToday } from '@/lib/utils/customerDay'
import {
  CreateSubscriptionState,
  billsNothing,
  chargesNothing,
  createSubscriptionAtom,
  effectiveSubscriptionPrices,
  soldPrices,
} from '@/pages/tenants/subscription/create/state'
import { useSubscriptionSale } from '@/pages/tenants/subscription/create/useSubscriptionSale'
import { listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { getCustomerById } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import { getInvoicingEntityProviders } from '@/rpc/api/invoicingentities/v1/invoicingentities-InvoicingEntitiesService_connectquery'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'

import { nextPeriodText } from './billingDay'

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

/**
 * Whether the subscription as set up charges nothing, and bills nothing at all (no credit either):
 * its charges, add-ons and minimum. Undefined while loading.
 */
export const useSaleCharges = (state: CreateSubscriptionState) => {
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
  const prices = soldPrices(
    sale.components,
    state.components,
    state.addOns.map(selected => ({
      priceOverride: selected.priceOverride,
      price: addOnsQuery.data.addOns.find(a => a.id === selected.addOnId)?.price,
    })),
    sale.currency
  )
  const minimum =
    state.minimumOverride ?? (state.dropMinimum ? undefined : version.minimumCommitment)
  const noMinimum = !minimum || minimum.amountSubunit <= 0n
  return {
    chargesNothing: noMinimum && chargesNothing(prices),
    billsNothing: noMinimum && billsNothing(prices),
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

/** The day billing starts: the start, after the trial; none until the start is a date. */
export const billingStartOf = (state: CreateSubscriptionState, trialDays: number) =>
  state.activationCondition === ActivationCondition.ON_START
    ? addDays(state.startDate, trialDays)
    : undefined

/**
 * How the subscription bills: its cycle and terms, how it is paid, then (folded) what its invoices
 * carry. Always open: one frame, its groups under grey subheads.
 */
export const BillingConfiguration = ({
  planId,
  trialDays,
  hasPhases,
}: {
  /** The plan subscribed to, once loaded. */
  planId?: string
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
  // Both online methods offered: each can be turned off, one at least kept.
  const bothOnline =
    !!providersQuery.data?.cardProvider && !!providersQuery.data?.directDebitProvider
  const currency = useSubscriptionSale(state).currency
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
    if (hasPhases && state.billingDayAnchor !== undefined) set({ billingDayAnchor: undefined })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hasPhases, state.billingDayAnchor])
  // A method turned off only holds while the entity offers both.
  useEffect(() => {
    if (!isLoadingProviders && !bothOnline && (!state.cardEnabled || !state.directDebitEnabled))
      set({ cardEnabled: true, directDebitEnabled: true })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isLoadingProviders, bothOnline, state.cardEnabled, state.directDebitEnabled])

  // Past invoices are skipped only for a start in the past, activated on it (a migration).
  const customer = customerQuery.data?.customer
  const customerTodayDay = customer ? customerToday(customer.timezone) : undefined
  const pastStart = !!customerTodayDay && mapDatev2(state.startDate) < customerTodayDay
  const onStart = state.activationCondition === ActivationCondition.ON_START
  useEffect(() => {
    if (state.skipPastInvoices && (!pastStart || !onStart)) set({ skipPastInvoices: false })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pastStart, onStart, state.skipPastInvoices])

  const start = billingStartOf(state, trialDays)
  const netTerms = state.netTerms ?? netTermsDefault?.netTerms
  const netHint =
    netTerms === 0
      ? 'Due on receipt'
      : netTerms !== undefined && start
        ? `First due ${format(addDays(start, netTerms), 'MMM d')}`
        : undefined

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
        <SettingsGroup title="Cycle and payment">
          <SettingsRow
            label="Billing cycle"
            hint={hasPhases ? undefined : nextPeriodText(state.billingDayAnchor, start)}
          >
            {hasPhases ? (
              <span className="block pt-1.5">On the start day</span>
            ) : (
              <Select
                value={state.billingDayAnchor ? String(state.billingDayAnchor) : 'start'}
                onValueChange={value =>
                  set({ billingDayAnchor: value === 'start' ? undefined : Number(value) })
                }
              >
                <SelectTrigger aria-label="Billing cycle">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="start">{billingDayLabel()}</SelectItem>
                  {BILLING_DAYS.map(day => (
                    <SelectItem key={day} value={String(day)}>
                      {billingDayLabel(day)}
                    </SelectItem>
                  ))}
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
              hint={onStart ? undefined : 'Needs a start date'}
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
          <SettingsRow label="Payment method">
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
          <PaymentMethodRows
            customerId={state.customerId}
            currency={currency}
            value={state}
            onChange={set}
          />
          <SettingsRow
            label="Collect payment automatically"
            hint={
              noProvider
                ? 'No card or direct debit provider'
                : offline
                  ? 'Online payment only'
                  : undefined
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
        {planId && (
          <Slot
            name="subscriptionCreate.portal"
            planId={planId}
            value={state.portal}
            onChange={portal => set({ portal })}
          />
        )}
      </div>

      <CollapsibleItem title="Invoices" summary={invoicesSummary}>
        <SettingsRow label="Finalize invoices automatically">
          <div className="flex justify-end">
            <Switch
              checked={state.autoAdvanceInvoices}
              onCheckedChange={autoAdvanceInvoices => set({ autoAdvanceInvoices })}
              aria-label="Finalize invoices automatically"
            />
          </div>
        </SettingsRow>
        <SettingsRow label="Purchase order" htmlFor="purchaseOrder">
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
