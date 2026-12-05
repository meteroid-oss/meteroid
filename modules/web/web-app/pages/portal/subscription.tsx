import { useMutation } from '@connectrpc/connect-query'
import { Skeleton } from '@md/ui'
import {
  AlertCircle,
  ArrowLeft,
  ArrowRight,
  Check,
  ChevronDown,
  ChevronRight,
  Clock,
  Zap,
} from 'lucide-react'
import { useRef, useState } from 'react'
import { useNavigate, useParams, useSearchParams } from 'react-router'
import { toast } from 'sonner'

import { portalCheckoutHref } from '@/features/checkout/utils/checkoutRedirect'
import { UsageBarChartDisplay } from '@/features/subscriptions/UsageBarChart'
import { useQuery } from '@/lib/connectrpc'
import { FeeType } from '@/rpc/api/prices/v1/models_pb'
import { SubscriptionFeeBillingPeriod } from '@/rpc/api/subscriptions/v1/models_pb'
import {
  cancelScheduledEvent,
  confirmPlanChange,
  getSubscriptionComponentUsage,
  getSubscriptionDetails,
  getUpcomingInvoice,
  listAvailableAddOns,
  listAvailablePlans,
  previewPlanChange,
  purchaseAddOn,
} from '@/rpc/portal/subscription/v1/subscription-PortalSubscriptionService_connectquery'
import {
  AddOnPurchaseStatus,
  ChangeDirection,
  PendingEventType,
  PlanChangeStatus,
} from '@/rpc/portal/subscription/v1/subscription_pb'
import { parseAndFormatDate } from '@/utils/date'
import { formatCurrency, formatCurrencyNoRounding } from '@/utils/numbers'
import { useForceTheme } from 'providers/ThemeProvider'

import { Contact } from './experience/Contact'
import {
  INVOICE_FOLLOWS,
  appliesOn,
  isDue,
  packLineView,
  planChangeDue,
  priceChangeText,
  priceChangeTitle,
} from './experience/format'
import { usePortalOverview } from './experience/hooks'
import { planPriceShort } from './experience/planPrice'
import {
  cheaperThanCurrent,
  isCurrentChoice,
  isPeriodSwitch,
  notOffered,
  notOfferedLabel,
  periodSwitchLabel,
  usePlanOption,
  variantFor,
  variantLabel,
} from './experience/variants'
import { customerError } from './experience/walletFormat'

import type { OptionChoice } from './experience/variants'
import type { AmendmentSummary, PlanChangePackLine } from '@/rpc/api/subscriptions/v1/models_pb'
import type {
  AvailableAddOn,
  AvailablePlan,
  AvailableOption,
  ComponentFee,
  DueNow,
  PortalUpcomingInvoice,
  PriceChangeLine,
} from '@/rpc/portal/subscription/v1/subscription_pb'
import type { KeyboardEvent } from 'react'

type Mode = 'idle' | 'changing' | 'confirmed'

type Selection = { plan: AvailablePlan; variant?: AvailableOption }

const cadenceLabel = (cadence: SubscriptionFeeBillingPeriod): string => {
  switch (cadence) {
    case SubscriptionFeeBillingPeriod.MONTHLY:
      return '/mo'
    case SubscriptionFeeBillingPeriod.QUARTERLY:
      return '/quarter'
    case SubscriptionFeeBillingPeriod.YEARLY:
      return '/yr'
    case SubscriptionFeeBillingPeriod.SEMIANNUAL:
      return '/6mo'
    case SubscriptionFeeBillingPeriod.ONE_TIME:
      return ''
    default:
      return ''
  }
}

const feeTypeLabel = (feeType: FeeType): string => {
  switch (feeType) {
    case FeeType.RATE:
      return 'Rate'
    case FeeType.SLOT:
      return 'Per seat'
    case FeeType.CAPACITY:
      return 'Capacity'
    case FeeType.USAGE:
      return 'Usage-based'
    case FeeType.EXTRA_RECURRING:
      return 'Recurring'
    case FeeType.ONE_TIME:
      return 'One-time'
    case FeeType.CREDIT:
      return 'Credit'
    default:
      return 'Fee'
  }
}

const formatComponentFee = (fee: ComponentFee, currency: string): string => {
  if (!fee.amount) {
    return feeTypeLabel(fee.feeType)
  }
  const amount = formatCurrencyNoRounding(fee.amount, currency)
  if (fee.feeType === FeeType.SLOT && fee.unit) {
    return `${amount}/${fee.unit}${cadenceLabel(fee.cadence)}`
  }
  return `${amount}${cadenceLabel(fee.cadence)}`
}

export const PortalSubscription = () => {
  useForceTheme('light')
  const { subscriptionId } = useParams<{ subscriptionId: string }>()
  const [searchParams] = useSearchParams()
  const token = searchParams.get('token')
  const navigate = useNavigate()

  const [mode, setMode] = useState<Mode>('idle')
  const [selectedPlan, setSelectedPlan] = useState<Selection | null>(null)
  const [confirmResult, setConfirmResult] = useState<{
    effectiveDate: string
    changeDirection: ChangeDirection
    invoicePending: boolean
  } | null>(null)

  const detailsQuery = useQuery(getSubscriptionDetails, { subscriptionId: subscriptionId! })
  const plansQuery = useQuery(
    listAvailablePlans,
    { subscriptionId: subscriptionId! },
    { enabled: mode === 'changing' }
  )
  const plans = plansQuery.data?.plans ?? []
  const { choices, option, setOption, showToggle } = usePlanOption(
    plans,
    plansQuery.data?.periodSwitch ?? false
  )
  const previewQuery = useQuery(
    previewPlanChange,
    {
      subscriptionId: subscriptionId!,
      newPlanVersionId: selectedPlan?.plan.planVersionId ?? '',
      option: selectedPlan?.variant?.id,
    },
    { enabled: mode === 'changing' && !!selectedPlan }
  )
  const upcomingInvoiceQuery = useQuery(
    getUpcomingInvoice,
    { subscriptionId: subscriptionId! },
    { enabled: mode === 'idle' && !!detailsQuery.data?.subscription }
  )

  const confirmMutation = useMutation(confirmPlanChange)
  const cancelMutation = useMutation(cancelScheduledEvent)

  const handleBackToPortal = () => {
    if (token) {
      window.location.href = `/portal/customer?token=${token}`
    } else {
      window.history.back()
    }
  }

  const handleSelectPlan = (plan: AvailablePlan, variant: AvailableOption | undefined) => {
    if (isCurrentChoice(plan, variant)) return
    setSelectedPlan({ plan, variant })
  }

  const handleChangeOption = (next: string) => {
    setOption(next)
    if (!selectedPlan) return
    const variant = variantFor(selectedPlan.plan, next)
    setSelectedPlan(
      isCurrentChoice(selectedPlan.plan, variant) || notOffered(selectedPlan.plan, variant)
        ? null
        : { plan: selectedPlan.plan, variant }
    )
  }

  const handleConfirm = async () => {
    if (!selectedPlan || !subscriptionId) return
    try {
      const res = await confirmMutation.mutateAsync({
        subscriptionId,
        newPlanVersionId: selectedPlan.plan.planVersionId,
        option: selectedPlan.variant?.id,
      })
      if (res.status === PlanChangeStatus.PLAN_CHANGE_CHECKOUT_REQUIRED && res.checkoutToken) {
        navigate(portalCheckoutHref(res.checkoutToken, window.location.href))
        return
      }
      setConfirmResult({
        effectiveDate: res.effectiveDate,
        changeDirection: res.changeDirection,
        invoicePending: res.invoicePending,
      })
      setMode('confirmed')
    } catch (e) {
      toast.error(customerError(e, 'Unable to change plan'))
    }
  }

  const handleCancelScheduledEvent = async () => {
    const pendingEvent = detailsQuery.data?.subscription?.pendingEvent
    const eventId = pendingEvent?.id
    if (!subscriptionId || !eventId) return
    // Guard: customers may only cancel events they scheduled themselves.
    if (!pendingEvent?.customerCancellable) return
    try {
      await cancelMutation.mutateAsync({ subscriptionId, eventId })
      detailsQuery.refetch()
    } catch (e) {
      toast.error(customerError(e, 'Unable to cancel the scheduled change'))
    }
  }

  const handleStartChange = () => {
    setSelectedPlan(null)
    setMode('changing')
  }

  const handleBack = () => {
    setSelectedPlan(null)
    setConfirmResult(null)
    setMode('idle')
    detailsQuery.refetch()
  }

  if (detailsQuery.error) {
    return (
      <div className="min-h-screen w-full bg-gray-50 flex items-center justify-center">
        <div className="max-w-sm mx-auto px-6 py-12 text-center">
          <div className="w-12 h-12 rounded-full bg-gray-100 flex items-center justify-center mx-auto mb-4">
            <AlertCircle className="h-5 w-5 text-gray-400" />
          </div>
          <h2 className="text-base font-semibold text-gray-900 mb-1.5">Something went wrong</h2>
          <p className="text-sm text-gray-500">
            There may be a connection issue or your session might be expired.
          </p>
        </div>
      </div>
    )
  }

  if (detailsQuery.isLoading || !detailsQuery.data?.subscription) {
    return (
      <div className="min-h-screen bg-gray-50">
        <div className="bg-white border-b border-gray-200">
          <div className="max-w-7xl mx-auto px-6 lg:px-8 h-14 flex items-center">
            <Skeleton height={14} width={100} />
          </div>
        </div>
        <div className="max-w-2xl mx-auto px-6 lg:px-8 py-12">
          <Skeleton height={200} className="rounded-xl" />
        </div>
      </div>
    )
  }

  const sub = detailsQuery.data.subscription

  return (
    <div className="min-h-screen bg-gray-50">
      {/* Header bar */}
      <div className="bg-white border-b border-gray-200">
        <div className="max-w-7xl mx-auto px-6 lg:px-8 h-14 flex items-center">
          <button
            onClick={mode === 'idle' ? handleBackToPortal : handleBack}
            className="flex items-center gap-1.5 text-sm text-gray-500 hover:text-gray-900 transition-colors"
          >
            <ArrowLeft size={16} />
            <span>{mode === 'idle' ? 'Back to portal' : 'Back'}</span>
          </button>
        </div>
      </div>

      {mode === 'idle' && (
        <IdleView
          sub={sub}
          subscriptionId={subscriptionId!}
          onChangePlan={handleStartChange}
          onCancelChange={handleCancelScheduledEvent}
          isCancelling={cancelMutation.isPending}
          upcomingInvoice={upcomingInvoiceQuery.data?.invoice}
          isLoadingInvoice={upcomingInvoiceQuery.isLoading}
          onRefetchDetails={() => detailsQuery.refetch()}
        />
      )}
      {mode === 'changing' && (
        <PlanChangeView
          plans={plans}
          isLoadingPlans={plansQuery.isLoading}
          selectedPlan={selectedPlan}
          onSelectPlan={handleSelectPlan}
          choices={showToggle ? choices : []}
          option={option}
          onChangeOption={handleChangeOption}
          selfServeDowngrade={plansQuery.data?.selfServeDowngrade ?? false}
          currentPlanName={sub.planName}
          currentHeadlineFee={sub.headlineFee}
          currency={sub.currency}
          preview={previewQuery.data}
          isLoadingPreview={previewQuery.isLoading}
          previewError={previewQuery.error}
          onConfirm={handleConfirm}
          isConfirming={confirmMutation.isPending}
        />
      )}
      {mode === 'confirmed' && (
        <ConfirmedView
          effectiveDate={confirmResult?.effectiveDate ?? null}
          isImmediate={!!confirmResult && isDue(confirmResult.effectiveDate)}
          isUpgrade={confirmResult?.changeDirection === ChangeDirection.UPGRADE}
          invoicePending={!!confirmResult?.invoicePending}
          onDone={handleBackToPortal}
        />
      )}
    </div>
  )
}

// ---------------------------------------------------------------------------
// Idle View — Current subscription overview
// ---------------------------------------------------------------------------

function IdleView({
  sub,
  subscriptionId,
  onChangePlan,
  onCancelChange,
  isCancelling,
  upcomingInvoice,
  isLoadingInvoice,
  onRefetchDetails,
}: {
  sub: {
    planName: string
    headlineFee?: ComponentFee
    currency: string
    currentPeriodEnd?: string
    status: string
    canChangePlan: boolean
    onlinePaymentEnabled: boolean
    pendingEvent?: {
      eventType: PendingEventType
      scheduledDate: string
      newPlanName?: string
      cancelReason?: string
      customerCancellable: boolean
      amendmentSummary?: AmendmentSummary
      priceChanges: PriceChangeLine[]
    }
  }
  subscriptionId: string
  onChangePlan: () => void
  onCancelChange: () => void
  isCancelling: boolean
  upcomingInvoice?: PortalUpcomingInvoice
  isLoadingInvoice: boolean
  onRefetchDetails: () => void
}) {
  const statusLower = sub.status.toLowerCase().replace('_', ' ')
  const isActive = statusLower === 'active'

  const addonsQuery = useQuery(
    listAvailableAddOns,
    { subscriptionId },
    { enabled: !!subscriptionId }
  )
  const purchaseMutation = useMutation(purchaseAddOn)
  const [purchasedAddonName, setPurchasedAddonName] = useState<string | null>(null)

  const handlePurchaseAddOn = async (addon: AvailableAddOn) => {
    // Add-ons can only be self-served when the subscription is on online payment.
    if (!sub.onlinePaymentEnabled) return
    try {
      const res = await purchaseMutation.mutateAsync({
        subscriptionId,
        addOnId: addon.addOnId,
      })

      if (
        res.status === AddOnPurchaseStatus.ADDON_PURCHASE_CHECKOUT_REQUIRED &&
        res.checkoutToken
      ) {
        window.location.href = portalCheckoutHref(res.checkoutToken, window.location.href)
        return
      }

      setPurchasedAddonName(res.addOnName ?? addon.name)
      addonsQuery.refetch()
      onRefetchDetails()
      setTimeout(() => setPurchasedAddonName(null), 3000)
    } catch (e) {
      toast.error(customerError(e, 'Unable to add this add-on'))
    }
  }

  const addons = addonsQuery.data?.addOns ?? []

  return (
    <div className="max-w-2xl mx-auto px-6 lg:px-8 py-12">
      <div className="bg-white rounded-xl border border-gray-200 shadow-sm overflow-hidden">
        <div className="p-6 sm:p-8">
          <div className="flex items-start justify-between mb-1">
            <p className="text-[11px] font-semibold text-gray-400 uppercase tracking-wider">
              Current plan
            </p>
            <span
              className={`inline-flex items-center gap-1.5 text-xs font-medium px-2.5 py-1 rounded-full ${
                isActive ? 'bg-green-50 text-green-700' : 'bg-gray-100 text-gray-600'
              }`}
            >
              {isActive && <span className="w-1.5 h-1.5 rounded-full bg-green-500" />}
              <span className="capitalize">{statusLower}</span>
            </span>
          </div>

          <h2 className="text-xl font-semibold text-gray-900 mt-2">{sub.planName}</h2>

          {sub.headlineFee && (
            <div className="flex items-baseline gap-1 mt-3">
              <span className="text-3xl font-semibold text-gray-900 tabular-nums">
                {formatCurrencyNoRounding(sub.headlineFee.amount, sub.currency)}
              </span>
              <span className="text-sm text-gray-400 font-medium">
                {cadenceLabel(sub.headlineFee.cadence)}
              </span>
            </div>
          )}

          {sub.currentPeriodEnd && (
            <p className="text-sm text-gray-500 mt-4">
              Current period ends {parseAndFormatDate(sub.currentPeriodEnd)}
            </p>
          )}
        </div>

        {/* Scheduled event banner */}
        {sub.pendingEvent && (
          <div
            className={`border-t border-gray-100 px-6 sm:px-8 py-4 ${
              sub.pendingEvent.eventType === PendingEventType.CANCEL
                ? 'bg-amber-50/60'
                : 'bg-blue-50/60'
            }`}
          >
            <div className="flex items-center justify-between gap-4">
              <div className="flex items-center gap-3 min-w-0">
                <div
                  className={`w-8 h-8 rounded-full flex items-center justify-center shrink-0 ${
                    sub.pendingEvent.eventType === PendingEventType.CANCEL
                      ? 'bg-amber-100'
                      : 'bg-blue-100'
                  }`}
                >
                  <Clock
                    size={15}
                    className={
                      sub.pendingEvent.eventType === PendingEventType.CANCEL
                        ? 'text-amber-600'
                        : 'text-blue-600'
                    }
                  />
                </div>
                <div className="min-w-0">
                  <p className="text-sm font-medium text-gray-900 truncate">
                    {sub.pendingEvent.eventType === PendingEventType.PLAN_CHANGE
                      ? `Switching to ${sub.pendingEvent.newPlanName}`
                      : sub.pendingEvent.eventType === PendingEventType.AMENDMENT
                        ? `Upcoming change on ${parseAndFormatDate(sub.pendingEvent.scheduledDate)}`
                        : sub.pendingEvent.eventType === PendingEventType.PRICE_CHANGE
                          ? 'Price change'
                          : 'Cancellation scheduled'}
                  </p>
                  <p className="text-xs text-gray-500 mt-0.5">
                    {sub.pendingEvent.eventType === PendingEventType.PRICE_CHANGE
                      ? priceChangeTitle(sub.pendingEvent)
                      : `Effective ${parseAndFormatDate(sub.pendingEvent.scheduledDate)}`}
                  </p>
                </div>
              </div>
              {sub.pendingEvent.customerCancellable ? (
                <button
                  onClick={onCancelChange}
                  disabled={isCancelling}
                  className="text-sm text-gray-500 hover:text-gray-900 font-medium shrink-0 disabled:opacity-50 transition-colors"
                >
                  {isCancelling ? 'Revoking...' : 'Revoke'}
                </button>
              ) : sub.pendingEvent.eventType === PendingEventType.PRICE_CHANGE ? null : (
                <span className="text-xs text-gray-400 italic shrink-0">
                  Scheduled by your account manager
                </span>
              )}
            </div>

            {/* Amendment summary — read-only list of upcoming changes */}
            {sub.pendingEvent.amendmentSummary && (
              <AmendmentSummaryList summary={sub.pendingEvent.amendmentSummary} />
            )}
            {sub.pendingEvent.eventType === PendingEventType.PRICE_CHANGE &&
              sub.pendingEvent.priceChanges.length > 0 && (
                <ul className="mt-3 space-y-0.5 pl-11">
                  {sub.pendingEvent.priceChanges.map((line, idx) => (
                    <li key={idx} className="text-xs text-gray-600 tabular-nums">
                      {priceChangeText(line, sub.currency)}
                    </li>
                  ))}
                </ul>
              )}
          </div>
        )}

        {/* Change plan CTA */}
        {/* A price change leaves the plan the customer's to change: theirs replaces it. */}
        {sub.canChangePlan &&
          (!sub.pendingEvent || sub.pendingEvent.eventType === PendingEventType.PRICE_CHANGE) && (
          <div className="border-t border-gray-100 px-6 sm:px-8 py-4">
            <button
              onClick={onChangePlan}
              className="w-full flex items-center justify-center gap-2 text-sm font-semibold text-gray-900 bg-gray-50 hover:bg-gray-100 border border-gray-200 rounded-lg py-2.5 transition-colors"
            >
              Change plan
              <ArrowRight size={15} />
            </button>
          </div>
        )}
      </div>

      {/* Available add-ons */}
      {addons.length > 0 && (
        <div className="bg-white rounded-xl border border-gray-200 shadow-sm overflow-hidden mt-6">
          <div className="p-6 sm:p-8">
            <p className="text-[11px] font-semibold text-gray-400 uppercase tracking-wider mb-4">
              Available add-ons
            </p>

            {purchasedAddonName && (
              <div className="flex items-center gap-2 mb-4 px-3 py-2 bg-green-50 rounded-lg">
                <Check size={14} className="text-green-600" />
                <p className="text-sm text-green-700 font-medium">
                  {purchasedAddonName} added successfully
                </p>
              </div>
            )}

            {!sub.onlinePaymentEnabled && (
              <div className="flex items-start gap-2 mb-4 px-3 py-2.5 bg-amber-50/60 rounded-lg">
                <AlertCircle size={14} className="text-amber-600 mt-0.5 shrink-0" />
                <p className="text-sm text-amber-700">
                  Adding add-ons isn&rsquo;t available for this subscription. Please contact your
                  account manager.
                </p>
              </div>
            )}

            <div className="space-y-3">
              {addons.map(addon => (
                <div
                  key={addon.addOnId}
                  className="flex items-center justify-between gap-4 p-4 border border-gray-100 rounded-lg"
                >
                  <div className="min-w-0 flex-1">
                    <p className="text-sm font-medium text-gray-900">{addon.name}</p>
                    {addon.description && (
                      <p className="text-xs text-gray-500 mt-0.5 line-clamp-2">
                        {addon.description}
                      </p>
                    )}
                    <div className="flex items-center gap-2 mt-1">
                      {addon.fee && (
                        <span className="text-xs text-gray-500 tabular-nums">
                          {formatComponentFee(addon.fee, sub.currency)}
                        </span>
                      )}
                      {addon.maxInstances != null && (
                        <span className="text-xs text-gray-400">
                          {addon.currentQuantity}/{addon.maxInstances} purchased
                        </span>
                      )}
                    </div>
                  </div>
                  <button
                    onClick={() => handlePurchaseAddOn(addon)}
                    disabled={
                      !sub.onlinePaymentEnabled ||
                      purchaseMutation.isPending ||
                      (addon.maxInstances != null && addon.currentQuantity >= addon.maxInstances)
                    }
                    className="text-sm font-semibold text-gray-900 bg-gray-50 hover:bg-gray-100 border border-gray-200 rounded-lg px-4 py-2 transition-colors disabled:opacity-50 shrink-0"
                  >
                    {purchaseMutation.isPending ? 'Processing...' : 'Buy'}
                  </button>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}

      {/* Upcoming invoice */}
      {!isLoadingInvoice && upcomingInvoice && subscriptionId && (
        <PortalUpcomingInvoiceCard invoice={upcomingInvoice} subscriptionId={subscriptionId} />
      )}
      {isLoadingInvoice && <Skeleton height={80} className="rounded-xl mt-6" />}
    </div>
  )
}

// ---------------------------------------------------------------------------
// Amendment Summary — compact read-only list of upcoming changes
// ---------------------------------------------------------------------------

function AmendmentSummaryList({ summary }: { summary: AmendmentSummary }) {
  const rows: { prefix: '+' | '−'; label: string }[] = [
    ...summary.addedComponentNames.map(label => ({ prefix: '+' as const, label })),
    ...summary.addedAddOnNames.map(label => ({ prefix: '+' as const, label })),
    ...summary.removedComponentNames.map(label => ({ prefix: '−' as const, label })),
    ...summary.removedAddOnNames.map(label => ({ prefix: '−' as const, label })),
  ]

  if (rows.length === 0) return null

  return (
    <ul className="mt-3 space-y-0.5 pl-11">
      {rows.map((row, idx) => (
        <li key={idx} className="text-xs text-gray-600 tabular-nums">
          <span
            className={`font-medium ${row.prefix === '+' ? 'text-green-600' : 'text-gray-400'}`}
          >
            {row.prefix}
          </span>{' '}
          {row.label}
        </li>
      ))}
    </ul>
  )
}

// ---------------------------------------------------------------------------
// Portal Upcoming Invoice Card
// ---------------------------------------------------------------------------

function PortalUpcomingInvoiceCard({
  invoice,
  subscriptionId,
}: {
  invoice: PortalUpcomingInvoice
  subscriptionId: string
}) {
  const [expanded, setExpanded] = useState(false)
  const currency = invoice.currency

  return (
    <div className="bg-white rounded-xl border border-gray-200 shadow-sm overflow-hidden mt-6">
      <button
        className="w-full px-6 sm:px-8 py-5 flex items-center justify-between cursor-pointer hover:bg-gray-50/50 transition-colors"
        onClick={() => setExpanded(!expanded)}
      >
        <div className="flex items-center gap-3">
          {expanded ? (
            <ChevronDown className="h-4 w-4 text-gray-400" />
          ) : (
            <ChevronRight className="h-4 w-4 text-gray-400" />
          )}
          <div className="text-left">
            <p className="text-sm font-semibold text-gray-900">Upcoming Invoice</p>
            <p className="text-xs text-gray-500 mt-0.5">
              {parseAndFormatDate(invoice.periodStart)} &mdash;{' '}
              {parseAndFormatDate(invoice.periodEnd)}
              {invoice.lineItems.length > 0 && (
                <span className="ml-1.5">
                  &middot; {invoice.lineItems.length} item
                  {invoice.lineItems.length !== 1 ? 's' : ''}
                </span>
              )}
            </p>
          </div>
        </div>
        <span className="text-lg font-semibold text-gray-900 tabular-nums">
          {formatCurrency(Number(invoice.total), currency)}
        </span>
      </button>

      {expanded && (
        <div className="border-t border-gray-100">
          {/* Line items */}
          <div className="divide-y divide-gray-100">
            {invoice.lineItems.map((line, idx) => (
              <PortalLineItemRow
                key={line.id || idx}
                line={line}
                currency={currency}
                subscriptionId={subscriptionId}
              />
            ))}
          </div>

          {/* Coupons */}
          {invoice.couponLineItems.length > 0 && (
            <div className="border-t border-gray-100 px-6 sm:px-8 py-3 space-y-1">
              {invoice.couponLineItems.map((coupon, idx) => (
                <div key={idx} className="flex justify-between text-sm">
                  <span className="text-gray-500">Coupon: {coupon.name}</span>
                  <span className="text-green-600 font-medium tabular-nums">
                    -{formatCurrency(Number(coupon.total), currency)}
                  </span>
                </div>
              ))}
            </div>
          )}

          {/* Totals */}
          <div className="border-t border-gray-100 px-6 sm:px-8 py-4 bg-gray-50/50 space-y-1.5">
            {invoice.discount > 0 && (
              <div className="flex justify-between text-sm text-gray-500">
                <span>Discount</span>
                <span className="tabular-nums">
                  -{formatCurrency(Number(invoice.discount), currency)}
                </span>
              </div>
            )}
            {invoice.promotionalCredits > 0 && (
              <div className="flex justify-between text-sm text-muted-foreground">
                <span>Promotional credit</span>
                <span className="tabular-nums">
                  -{formatCurrency(Number(invoice.promotionalCredits), currency)}
                </span>
              </div>
            )}
            {invoice.taxAmount > 0 && (
              <div className="flex justify-between text-sm text-gray-500">
                <span>Tax</span>
                <span className="tabular-nums">
                  {formatCurrency(Number(invoice.taxAmount), currency)}
                </span>
              </div>
            )}
            <div className="flex justify-between text-sm font-semibold text-gray-900 pt-1 border-t border-gray-200">
              <span>Total</span>
              <span className="tabular-nums">
                {formatCurrency(Number(invoice.total), currency)}
              </span>
            </div>
            {invoice.amountDue !== invoice.total && (
              <div className="flex justify-between text-sm font-semibold text-gray-900">
                <span>Amount due</span>
                <span className="tabular-nums">
                  {formatCurrency(Number(invoice.amountDue), currency)}
                </span>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  )
}

function PortalLineItemRow({
  line,
  currency,
  subscriptionId,
}: {
  line: PortalUpcomingInvoice['lineItems'][number]
  currency: string
  subscriptionId: string
}) {
  const [showUsage, setShowUsage] = useState(false)
  const [showSubLines, setShowSubLines] = useState(false)
  const hasMetric = Boolean(line.metricId)
  const hasSubLines = line.subLineItems.length > 0

  const usageQuery = useQuery(
    getSubscriptionComponentUsage,
    {
      subscriptionId,
      metricId: line.metricId ?? '',
      startDate: line.startDate || undefined,
      endDate: line.endDate || undefined,
    },
    { enabled: showUsage && hasMetric }
  )

  return (
    <div>
      {/* Component header */}
      <div className="px-6 sm:px-8 py-2.5 flex items-center justify-between">
        <div className="min-w-0 flex-1">
          <p className="text-sm text-gray-900 font-medium truncate">{line.name}</p>
        </div>
        <span className="text-sm font-medium text-gray-900 tabular-nums ml-4">
          {formatCurrency(Number(line.subtotal), currency)}
        </span>
      </div>

      {/* Simple line: qty × price shown inline */}
      {!hasSubLines && line.quantity && line.unitPrice && (
        <div className="px-6 sm:px-8 -mt-1.5 pb-1">
          <p className="text-xs text-gray-500 tabular-nums">
            {line.quantity} &times; {formatCurrencyNoRounding(line.unitPrice, currency)}
          </p>
        </div>
      )}

      {/* Subline toggle + rows */}
      {hasSubLines && (
        <div className="px-6 sm:px-8 -mt-1 pb-1.5">
          <button
            className="text-[11px] text-blue-600 hover:underline cursor-pointer flex items-center gap-1 mb-0.5"
            onClick={() => setShowSubLines(!showSubLines)}
          >
            <ChevronDown
              className={`h-3 w-3 transition-transform ${showSubLines ? '' : '-rotate-90'}`}
            />
            {showSubLines ? 'Hide breakdown' : `${line.subLineItems.length} line items`}
          </button>
          {showSubLines &&
            line.subLineItems.map((sub, idx) => {
              const label = formatPortalSubLineName(sub)
              return (
                <div key={idx} className="flex items-baseline justify-between py-px text-[12px]">
                  <span className="text-gray-500 pl-3">{label}</span>
                  <div className="flex items-baseline gap-4 ml-4">
                    <span className="text-gray-400 tabular-nums text-[11px]">
                      {sub.quantity && sub.unitPrice
                        ? `${sub.quantity} × ${formatCurrencyNoRounding(sub.unitPrice, currency)}`
                        : ''}
                    </span>
                    <span className="text-gray-500 tabular-nums w-16 text-right">
                      {formatCurrency(Number(sub.total), currency)}
                    </span>
                  </div>
                </div>
              )
            })}
        </div>
      )}

      {/* Usage details toggle + chart */}
      {hasMetric && (
        <div className="px-6 sm:px-8 pb-2.5">
          <button
            className="text-[11px] text-blue-600 hover:underline cursor-pointer flex items-center gap-1"
            onClick={() => setShowUsage(!showUsage)}
          >
            <ChevronDown
              className={`h-3 w-3 transition-transform ${showUsage ? '' : '-rotate-90'}`}
            />
            {showUsage ? 'Hide usage details' : 'Show usage details'}
          </button>
          {showUsage && (
            <div className="mt-2">
              {usageQuery.isLoading && <div className="h-10 bg-gray-100 animate-pulse rounded" />}
              {usageQuery.isError && (
                <p className="text-[11px] text-gray-400 py-2">Failed to load usage data</p>
              )}
              {usageQuery.data && (
                <UsageBarChartDisplay
                  data={usageQuery.data}
                  groupByDimensions={
                    Object.keys(line.groupByDimensions).length > 0
                      ? line.groupByDimensions
                      : undefined
                  }
                />
              )}
            </div>
          )}
        </div>
      )}
    </div>
  )
}

function formatPortalSubLineName(
  sub: PortalUpcomingInvoice['lineItems'][number]['subLineItems'][number]
): string {
  if (sub.sublineAttributes.case === 'matrix') {
    const m = sub.sublineAttributes.value
    return m.dimension2Value ? `${m.dimension1Value} / ${m.dimension2Value}` : m.dimension1Value
  }
  return sub.name
}

// ---------------------------------------------------------------------------
// Plan Change View — Centered single-column layout
// ---------------------------------------------------------------------------

function PlanChangeView({
  plans,
  isLoadingPlans,
  selectedPlan,
  onSelectPlan,
  choices,
  option,
  onChangeOption,
  selfServeDowngrade,
  currentPlanName,
  currentHeadlineFee,
  currency,
  preview,
  isLoadingPreview,
  previewError,
  onConfirm,
  isConfirming,
}: {
  plans: AvailablePlan[]
  isLoadingPlans: boolean
  selectedPlan: Selection | null
  onSelectPlan: (plan: AvailablePlan, variant: AvailableOption | undefined) => void
  choices: OptionChoice[]
  option: string | undefined
  onChangeOption: (alias: string) => void
  selfServeDowngrade: boolean
  currentPlanName: string
  currentHeadlineFee?: ComponentFee
  currency: string
  preview:
    | {
        preview?: {
          effectiveDate: string
          changeDirection: ChangeDirection
          proration?: {
            creditsTotalCents: bigint
            chargesTotalCents: bigint
            netAmountCents: bigint
            dueNow?: DueNow
            prorationFactor: number
            daysRemaining: number
            daysInPeriod: number
            packChanges: PlanChangePackLine[]
          }
          componentChanges: {
            componentName: string
            isNew: boolean
            currentFee?: ComponentFee
            newFee?: ComponentFee
          }[]
        }
        newPlanName: string
      }
    | undefined
  isLoadingPreview: boolean
  previewError: unknown
  onConfirm: () => void
  isConfirming: boolean
}) {
  const targetPlan = selectedPlan?.plan
  const targetVariant = selectedPlan?.variant
  const { overview } = usePortalOverview()
  const targetHeadlineFee = targetPlan?.headlineFee
  const downgradeBlocked =
    preview?.preview?.changeDirection === ChangeDirection.DOWNGRADE &&
    !selfServeDowngrade &&
    !targetPlan?.isCurrent
  const periodSwitch =
    targetPlan && targetVariant && isPeriodSwitch(targetPlan, targetVariant)
      ? targetVariant
      : undefined
  const appliesNow = isDue(preview?.preview?.effectiveDate)

  return (
    <div className="max-w-xl mx-auto px-6 py-10">
      <h1 className="text-2xl font-semibold text-gray-900">Change your plan</h1>
      <p className="text-sm text-gray-500 mt-1.5">
        {currentPlanName} · upgrades apply now, prorated; downgrades at the end of your period
      </p>

      {choices.length >= 2 && (
        <div className="mt-6 flex justify-center">
          <OptionToggle choices={choices} value={option} onChange={onChangeOption} />
        </div>
      )}

      {/* Plan cards */}
      {isLoadingPlans ? (
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 mt-8">
          {[1, 2, 3].map(i => (
            <Skeleton key={i} height={120} className="rounded-xl" />
          ))}
        </div>
      ) : plans.length === 0 ? (
        <div className="text-center py-16">
          <p className="text-sm text-gray-500">
            No other plans are available for self-service switching.
          </p>
        </div>
      ) : (
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 mt-8">
          {plans.map(plan => {
            const variant = variantFor(plan, option)
            return (
              <PlanCard
                key={plan.planId}
                plan={plan}
                variant={variant}
                shown={choices.length >= 2 ? option : undefined}
                currency={currency}
                notOfferedHint={
                  notOffered(plan, variant)
                    ? notOfferedLabel(choices.find(c => c.alias === option))
                    : undefined
                }
                contactToDowngrade={
                  !selfServeDowngrade && cheaperThanCurrent(plans, plan, variant, option)
                }
                isSelected={selectedPlan?.plan.planId === plan.planId}
                onSelect={() => onSelectPlan(plan, variant)}
              />
            )
          })}
        </div>
      )}

      {/* Inline summary — shown when a plan is selected */}
      {targetPlan && (
        <div className="mt-8 space-y-4">
          {/* Order details */}
          <div className="bg-white rounded-xl border border-gray-200 p-5">
            <p className="text-sm font-semibold text-gray-900 mb-3">Order details</p>
            <div className="flex items-start gap-3">
              <div className="flex-1 min-w-0">
                <p className="text-[10px] font-semibold text-gray-400 uppercase tracking-wider">
                  Current
                </p>
                <p className="text-sm font-semibold text-gray-900 mt-1 truncate">
                  {currentPlanName}
                </p>
                {currentHeadlineFee && (
                  <p className="text-xs text-gray-500 mt-0.5 tabular-nums">
                    {formatComponentFee(currentHeadlineFee, currency)}
                  </p>
                )}
              </div>
              <div className="flex items-center px-1 pt-5">
                <ArrowRight size={16} className="text-gray-300" />
              </div>
              <div className="flex-1 min-w-0">
                <p className="text-[10px] font-semibold text-blue-600 uppercase tracking-wider">
                  New plan
                </p>
                <p className="text-sm font-semibold text-gray-900 mt-1 truncate">
                  {preview?.newPlanName ?? targetPlan.planName}
                </p>
                {variantLabel(targetPlan, targetVariant) && (
                  <p className="text-xs text-gray-500 mt-0.5 truncate">
                    {variantLabel(targetPlan, targetVariant)}
                  </p>
                )}
                {targetVariant?.price ? (
                  <p className="text-xs text-gray-500 mt-0.5 tabular-nums">
                    {planPriceShort(targetVariant.price)}
                  </p>
                ) : (
                  targetHeadlineFee && (
                    <p className="text-xs text-gray-500 mt-0.5 tabular-nums">
                      {formatComponentFee(targetHeadlineFee, currency)}
                    </p>
                  )
                )}
              </div>
            </div>
          </div>

          {/* Effective date */}
          {isLoadingPreview && <Skeleton height={56} className="rounded-xl" />}

          {!isLoadingPreview && !!previewError && (
            <div
              role="alert"
              className="bg-white rounded-xl border border-gray-200 p-4 flex items-center gap-3"
            >
              <AlertCircle className="h-4 w-4 text-gray-400 shrink-0" />
              <p className="text-sm text-gray-500">
                {customerError(previewError, 'Unable to load preview')}
              </p>
            </div>
          )}

          {!isLoadingPreview && !previewError && preview?.preview && (
            <div className="bg-white rounded-xl border border-gray-200 p-4">
              <div className="flex gap-3">
                {appliesNow ? (
                  <Zap size={16} className="text-green-500 mt-0.5 shrink-0" />
                ) : (
                  <Clock size={16} className="text-gray-400 mt-0.5 shrink-0" />
                )}
                <div className="text-sm text-gray-700">
                  <p>
                    {appliesOn(preview.preview.effectiveDate)}: your plan changes to{' '}
                    <span className="font-medium">{preview.newPlanName}</span>.
                  </p>
                  {!downgradeBlocked && appliesNow && preview.preview.proration && (
                    <p className="mt-1.5 text-xs text-gray-500">
                      A prorated adjustment will be billed:{' '}
                      <span className="font-medium tabular-nums">
                        {formatCurrency(
                          planChangeDue(preview.preview.proration).dueToday,
                          currency
                        )}
                      </span>{' '}
                      due today.
                    </p>
                  )}
                  {!downgradeBlocked &&
                    appliesNow &&
                    preview.preview.proration?.packChanges.map((line, idx) => {
                      const view = packLineView(line, currency)
                      return view ? (
                        <p
                          key={`${line.kind}-${line.name}-${idx}`}
                          className="mt-1 flex justify-between gap-3 text-xs text-gray-500"
                        >
                          <span>
                            {view.label} · {line.name}
                          </span>
                          <span className="font-medium tabular-nums shrink-0">{view.value}</span>
                        </p>
                      ) : null
                    })}
                </div>
              </div>
            </div>
          )}

          {/* Confirm button */}
          {downgradeBlocked ? (
            <p
              role="status"
              className="w-full text-sm font-medium text-gray-700 text-center bg-white border border-gray-200 rounded-lg py-3"
            >
              Downgrades are arranged by our team: please{' '}
              <Contact label="contact us" email={overview?.invoicingEntityContactEmail} />.
            </p>
          ) : (
            <button
              onClick={onConfirm}
              disabled={isConfirming || isLoadingPreview || !!previewError}
              className="w-full text-sm font-semibold text-white bg-gray-900 hover:bg-gray-800 rounded-lg py-3 disabled:opacity-50 transition-colors"
            >
              {isConfirming
                ? 'Confirming...'
                : periodSwitch
                  ? periodSwitchLabel(periodSwitch)
                  : preview?.preview?.changeDirection === ChangeDirection.UPGRADE
                    ? `Upgrade to ${preview?.newPlanName ?? targetPlan.planName}`
                    : `Switch to ${preview?.newPlanName ?? targetPlan.planName}`}
            </button>
          )}

          {!downgradeBlocked && preview?.preview && !appliesNow && (
            <p className="text-[11px] text-gray-400 text-center leading-relaxed">
              Your current features remain active until the transition date.
            </p>
          )}
        </div>
      )}
    </div>
  )
}

// ---------------------------------------------------------------------------
// Option toggle
// ---------------------------------------------------------------------------

function OptionToggle({
  choices,
  value,
  onChange,
}: {
  choices: OptionChoice[]
  value: string | undefined
  onChange: (alias: string) => void
}) {
  const refs = useRef<(HTMLButtonElement | null)[]>([])
  const activeIndex = Math.max(0, choices.findIndex(c => c.alias === value))

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = ['ArrowRight', 'ArrowDown'].includes(e.key)
      ? 1
      : ['ArrowLeft', 'ArrowUp'].includes(e.key)
        ? -1
        : 0
    if (!step) return
    e.preventDefault()
    const next = (activeIndex + step + choices.length) % choices.length
    onChange(choices[next].alias)
    refs.current[next]?.focus()
  }

  return (
    <div
      role="radiogroup"
      aria-label="Option"
      onKeyDown={onKeyDown}
      className="inline-flex gap-0.5 rounded-lg border border-gray-200 bg-gray-100 p-0.5"
    >
      {choices.map((c, i) => {
        const checked = i === activeIndex
        return (
          <button
            key={c.alias}
            ref={el => {
              refs.current[i] = el
            }}
            type="button"
            role="radio"
            aria-checked={checked}
            tabIndex={checked ? 0 : -1}
            onClick={() => onChange(c.alias)}
            className={`rounded-md px-3.5 py-1.5 text-xs transition-colors ${
              checked
                ? 'bg-white font-semibold text-gray-900 shadow-sm'
                : 'font-medium text-gray-500 hover:text-gray-900'
            }`}
          >
            {c.name}
          </button>
        )
      })}
    </div>
  )
}

// ---------------------------------------------------------------------------
// Plan Card
// ---------------------------------------------------------------------------

function PlanCard({
  plan,
  variant,
  shown,
  currency,
  notOfferedHint,
  contactToDowngrade,
  isSelected,
  onSelect,
}: {
  plan: AvailablePlan
  variant: AvailableOption | undefined
  /** The option alias the switch shows, its name said there. */
  shown?: string
  currency: string
  notOfferedHint?: string
  contactToDowngrade: boolean
  isSelected: boolean
  onSelect: () => void
}) {
  const isCurrent = isCurrentChoice(plan, variant)
  const label = variantLabel(plan, variant, shown)

  return (
    <button
      type="button"
      onClick={onSelect}
      aria-pressed={isSelected}
      disabled={isCurrent || !!notOfferedHint}
      className={`relative text-left rounded-xl p-5 transition-all duration-150 border-2 outline-none ${
        notOfferedHint
          ? 'bg-gray-50/80 border-gray-200 cursor-default opacity-60'
          : isCurrent
            ? 'bg-gray-50/80 border-gray-200 cursor-default'
            : isSelected
              ? 'bg-white border-gray-900 shadow-sm'
              : 'bg-white border-gray-200 hover:border-gray-300 hover:shadow-sm cursor-pointer'
      }`}
    >
      {/* Top-right indicator */}
      {isCurrent && (
        <span className="absolute top-4 right-4 text-[10px] font-semibold uppercase tracking-wider text-gray-400">
          Current
        </span>
      )}
      {isSelected && (
        <span className="absolute top-4 right-4">
          <span className="w-5 h-5 rounded-full bg-gray-900 flex items-center justify-center">
            <Check size={12} className="text-white" strokeWidth={3} />
          </span>
        </span>
      )}

      <h3 className="text-base font-semibold text-gray-900 pr-12">{plan.planName}</h3>

      {label && <p className="text-[11px] font-medium text-gray-400 mt-0.5">{label}</p>}

      {notOfferedHint ? (
        <p className="text-sm text-gray-500 font-medium mt-1">{notOfferedHint}</p>
      ) : (variant?.price ?? plan.price) ? (
        <p className="text-sm text-gray-900 font-medium mt-1 tabular-nums">
          {planPriceShort((variant?.price ?? plan.price)!)}
        </p>
      ) : (
        plan.headlineFee && (
          <p className="text-sm text-gray-900 font-medium mt-1 tabular-nums">
            {formatComponentFee(plan.headlineFee, currency)}
          </p>
        )
      )}

      {plan.description && (
        <p className="text-xs text-gray-500 mt-1.5 line-clamp-2 leading-relaxed">
          {plan.description}
        </p>
      )}

      {variant && isPeriodSwitch(plan, variant) && (
        <p className="text-xs font-semibold text-blue-600 mt-2">{periodSwitchLabel(variant)}</p>
      )}

      {contactToDowngrade && <p className="text-xs text-gray-400 mt-2">Contact us to downgrade</p>}
    </button>
  )
}

// ---------------------------------------------------------------------------
// Confirmed View
// ---------------------------------------------------------------------------

function ConfirmedView({
  effectiveDate,
  isImmediate,
  isUpgrade,
  invoicePending,
  onDone,
}: {
  effectiveDate: string | null
  isImmediate: boolean
  isUpgrade: boolean
  invoicePending: boolean
  onDone: () => void
}) {
  return (
    <div className="max-w-md mx-auto px-6 py-24 text-center">
      <div className="inline-flex items-center justify-center w-14 h-14 rounded-full bg-green-50 mb-5">
        <Check size={28} className="text-green-500" />
      </div>
      <h2 className="text-xl font-semibold text-gray-900 mb-2">
        {!isImmediate ? 'Plan change confirmed' : isUpgrade ? 'Plan upgraded' : 'Plan updated'}
      </h2>
      {effectiveDate && (
        <p className="text-sm text-gray-500 mb-8 leading-relaxed">
          {isImmediate ? (
            <>
              Your new plan applies from today.
              <br />
              {invoicePending
                ? INVOICE_FOLLOWS
                : 'A prorated adjustment will appear on your next invoice.'}
            </>
          ) : (
            <>
              Your plan will switch on {parseAndFormatDate(effectiveDate)}.
              <br />
              Your current features remain active until then.
            </>
          )}
        </p>
      )}
      <button
        onClick={onDone}
        className="text-sm font-semibold text-white bg-gray-900 hover:bg-gray-800 rounded-lg px-8 py-2.5 transition-colors"
      >
        Back to portal
      </button>
    </div>
  )
}
