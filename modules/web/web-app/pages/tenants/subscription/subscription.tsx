import { skipToken, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Skeleton,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { formatDistanceToNowStrict, parseISO } from 'date-fns'
import {
  ArrowLeftRight,
  ChevronDown,
  Clock,
  ExternalLink,
  Pencil,
  Plus,
  SlidersHorizontal,
  TriangleAlert,
} from 'lucide-react'
import { ReactNode, useMemo, useState } from 'react'
import { useNavigate } from 'react-router'
import { toast } from 'sonner'

import { CopyToClipboardButton } from '@/components/CopyToClipboard'
import { LocalId } from '@/components/LocalId'
import {
  DetailColumns,
  DetailMain,
  DetailPageFrame,
  DetailRow as SharedDetailRow,
  DetailSections,
  DetailSidebar,
  DetailTitle,
  SidebarSection,
  SidebarSeparator,
} from '@/components/layouts/DetailLayout'
import { Slot, slotItems, useVisibleItems } from '@/edition'
import { EntityActivityTimeline } from '@/features/activity/EntityActivityTimeline'
import { AddCreditDialog } from '@/features/credit/AddCreditDialog'
import { WalletSettingsDialog } from '@/features/credit/WalletSettingsDialog'
import { walletTitle } from '@/features/credit/format'
import { chargedMethodLabel } from '@/features/credit/paymentMethods'
import { CustomPropertyValue } from '@/features/customproperties/CustomPropertyValue'
import { useCustomPropertyRows } from '@/features/customproperties/useCustomPropertyRows'
import { useResourceTypes } from '@/features/resources/hooks'
import {
  IntegrationType,
  SyncSubscriptionModal,
} from '@/features/settings/integrations/SyncSubscriptionModal'
import { CancelSubscriptionModal } from '@/features/subscriptions/CancelSubscriptionModal'
import { EditSubscriptionModal } from '@/features/subscriptions/EditSubscriptionModal'
import { FeatureUsageList, byUsage } from '@/features/subscriptions/FeatureUsageList'
import { SlotTransactionsModal } from '@/features/subscriptions/SlotTransactionsModal'
import { SubscribedForDetail, SubscribedForWarnings } from '@/features/subscriptions/SubscribedFor'
import { SubscriptionAttention } from '@/features/subscriptions/SubscriptionAttention'
import { SubscriptionCreditSummary } from '@/features/subscriptions/SubscriptionCreditSummary'
import { SubscriptionEntitlementsCard } from '@/features/subscriptions/SubscriptionEntitlementsCard'
import { SubscriptionGrantsSection } from '@/features/subscriptions/SubscriptionGrantsSection'
import { SubscriptionInvoicesTable } from '@/features/subscriptions/SubscriptionInvoicesTable'
import { type KeyFact, SubscriptionKeyFacts } from '@/features/subscriptions/SubscriptionKeyFacts'
import { SubscriptionMinimumProgress } from '@/features/subscriptions/SubscriptionMinimumProgress'
import { SubscriptionNextInvoice } from '@/features/subscriptions/SubscriptionNextInvoice'
import { SubscriptionPricingTerms } from '@/features/subscriptions/SubscriptionPricingTerms'
import { SubscriptionSectionCard } from '@/features/subscriptions/SubscriptionSectionCard'
import { SubscriptionStatusBadge } from '@/features/subscriptions/SubscriptionStatusBadge'
import { useSubscriptionUsage } from '@/features/subscriptions/SubscriptionUsageSection'
import { UpdateSlotModal } from '@/features/subscriptions/UpdateSlotModal'
import { invalidateSubscriptionBilling } from '@/features/subscriptions/invalidateSubscriptionBilling'
import {
  planChangeLabel,
  planChangeTarget,
} from '@/features/subscriptions/planChange/scheduledPlanChange'
import {
  isPastDue,
  issueDay,
  nextInvoiceAmount,
  nextInvoiceTitle,
  outstandingFact,
  overdueDetails,
  primaryAction,
  termOpening,
} from '@/features/subscriptions/subscriptionOverview'
import {
  billsNothing,
  summarizeSubscriptionPrice,
} from '@/features/subscriptions/subscriptionPrice'
import { subscriptionWallets } from '@/features/subscriptions/subscriptionWallets'
import { SubscriptionTrialSection } from '@/features/subscriptions/trial/SubscriptionTrialSection'
import { useSlotCounts, useUsageUnits } from '@/features/subscriptions/useUsageUnits'
import { formatDateRange, formatShortDay } from '@/features/subscriptions/utils/dates'
import { useBasePath } from '@/hooks/useBasePath'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { formatCurrency } from '@/lib/utils/numbers'
import { getLatestConnMeta } from '@/pages/tenants/utils'
import { listConnectors } from '@/rpc/api/connectors/v1/connectors-ConnectorsService_connectquery'
import { ConnectorProviderEnum } from '@/rpc/api/connectors/v1/models_pb'
import { getCustomerById } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import { PlanType } from '@/rpc/api/plans/v1/models_pb'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import {
  ActivationCondition,
  PaymentMethodsConfig,
  PendingScheduledEvent,
  ScheduledEventType,
  SubscriptionFee,
  SubscriptionStatus,
} from '@/rpc/api/subscriptions/v1/models_pb'
import {
  activateSubscription,
  cancelScheduledEvent,
  generateCheckoutToken,
  getSubscriptionDetails,
  getSubscriptionReceivables,
  getUpcomingInvoice,
  listSubscriptions,
} from '@/rpc/api/subscriptions/v1/subscriptions-SubscriptionsService_connectquery'
import { listCustomerWallets } from '@/rpc/api/wallets/v1/wallets-WalletsService_connectquery'
import { parseAndFormatDate } from '@/utils/date'
import { useTypedParams } from '@/utils/params'

import type { SeatLedger, SlotUpdateData } from '@/features/subscriptions/SubscriptionPricingTerms'
import type { CreditUnitNames, PricedFee } from '@/features/subscriptions/subscriptionPrice'
import type { Subscription as SubscriptionModel } from '@/rpc/api/subscriptions/v1/models_pb'
import type { Wallet } from '@/rpc/api/wallets/v1/models_pb'

const OTHERS_SHOWN = 3

const paymentChannel = (config?: PaymentMethodsConfig): string => {
  switch (config?.config.case) {
    case 'bankTransfer':
      return 'bank transfer'
    case 'external':
      return 'paid outside Meteroid'
    default:
      return 'online payment'
  }
}

// The sidebar's rows and groups, shared with the other detail pages (`label` as before).
const DetailRow = ({
  label,
  value,
  link,
  externalLink,
}: {
  label: string
  value: ReactNode
  link?: string
  externalLink?: string
}) => <SharedDetailRow title={label} value={value} link={link} externalLink={externalLink} />

const DetailSection = ({ title, children }: { title: string; children: ReactNode }) => (
  <SidebarSection title={title}>{children}</SidebarSection>
)

/** When the subscription started, changes, renews or ends, with the undo of a cancellation. */
const TermSection = ({
  subscription,
  pendingEvents,
  canManage,
  onUndone,
}: {
  subscription: SubscriptionModel
  pendingEvents: PendingScheduledEvent[]
  canManage: boolean
  onUndone: () => void
}) => {
  const moduleContext = { customerId: subscription.customerId, subscriptionId: subscription.id }
  const undo = useMutation(cancelScheduledEvent, {
    onSuccess: () => {
      toast.success('Cancellation undone: the subscription renews as usual')
      onUndone()
    },
    onError: (error: Error) => toast.error(`Failed to undo the cancellation: ${error.message}`),
  })
  const cancellation = pendingEvents.find(e => e.eventType === ScheduledEventType.CANCEL)
  const planChange = pendingEvents.find(e => e.eventType === ScheduledEventType.PLAN_CHANGE)
  const ends = cancellation?.scheduledDate ?? subscription.endDate
  const opening = termOpening(subscription)
  const periodEnd = opening.renews ? subscription.currentPeriodEnd : undefined

  return (
    <DetailSection title="Term">
      <DetailRow label={opening.label} value={opening.value} />
      {planChange && (
        <DetailRow
          label={planChangeLabel(planChange, subscription.planId)}
          value={parseAndFormatDate(planChange.scheduledDate)}
        />
      )}
      {ends ? (
        <DetailRow
          label="Ends"
          value={`${parseAndFormatDate(ends)}${cancellation ? ' · cancellation pending' : ''}`}
        />
      ) : (
        periodEnd && (
          <DetailRow
            label="Renews"
            value={`${parseAndFormatDate(periodEnd)}${planChange ? ` · on ${planChangeTarget(planChange, subscription.planId).name}` : ''}`}
          />
        )
      )}
      <Slot name="subscriptionDetail.termRows" {...moduleContext} />
      {cancellation && canManage && (
        <Button
          size="sm"
          variant="secondary"
          className="mt-2 w-full"
          disabled={undo.isPending}
          onClick={() => undo.mutate({ eventId: cancellation.id, subscriptionId: subscription.id })}
        >
          Undo cancellation
        </Button>
      )}
    </DetailSection>
  )
}

const meteredMetricIds = (fee?: SubscriptionFee): string[] => {
  const f = fee?.fee
  return f && (f.case === 'usage' || f.case === 'capacity') ? [f.value.metricId] : []
}

const slotUnitsOf = (fee?: SubscriptionFee): { unit: string; quantityId?: string }[] => {
  const f = fee?.fee
  return f && f.case === 'slot' ? [{ unit: f.value.unit, quantityId: f.value.quantityId }] : []
}

const LIVE_STATUSES = [SubscriptionStatus.ACTIVE, SubscriptionStatus.TRIALING]

export const Subscription = () => {
  const navigate = useNavigate()
  const basePath = useBasePath()
  const isExpress = useIsExpressOrganization()
  const { hasTypes: hasResourceTypes } = useResourceTypes()
  const { has } = usePermissions()
  const canManageSubscriptions = has('billing:subscriptions:manage')
  const canManageCredit = has('billing:payments:manage')
  const canViewInvoices = has('billing:invoices:read')

  const [showSyncHubspotModal, setShowSyncHubspotModal] = useState(false)
  const [showCancelModal, setShowCancelModal] = useState(false)
  const [showEditModal, setShowEditModal] = useState(false)
  const [slotUpdateData, setSlotUpdateData] = useState<SlotUpdateData | null>(null)
  const [slotTransactionsUnit, setSlotTransactionsUnit] = useState<SeatLedger | null>(null)
  const [walletAction, setWalletAction] = useState<{
    action: 'add' | 'configure'
    wallet: Wallet
  } | null>(null)

  const { subscriptionId } = useTypedParams()
  const subscriptionQuery = useQuery(
    getSubscriptionDetails,
    { subscriptionId: subscriptionId ?? '' },
    { enabled: Boolean(subscriptionId) }
  )

  const details = subscriptionQuery.data
  const data = details?.subscription
  const moduleContext = { customerId: data?.customerId ?? '', subscriptionId: data?.id ?? '' }
  const moduleActions = useVisibleItems(slotItems('subscriptionDetail.actions'), moduleContext)
  // The module list is fixed at build time, so this hook is always called, or never.
  const currentPhase = slotItems('subscriptionDetail.phases')[0]?.useCurrentPhase(moduleContext)
  const contractFacts =
    slotItems('subscriptionDetail.phases')[0]?.useContractFacts?.(moduleContext) ?? []
  const [openModuleAction, setOpenModuleAction] = useState<string>()
  const OpenModuleDialog = moduleActions.find(action => action.id === openModuleAction)?.Dialog

  const customPropertyRows = useCustomPropertyRows(
    CustomPropertyEntityType.SUBSCRIPTION,
    data?.customProperties
  )

  const planVersionQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: data?.planVersionId ?? '' },
    { enabled: Boolean(data?.planVersionId) }
  )
  const queryClient = useQueryClient()

  const planType = planVersionQuery.data?.plan?.plan?.planType
  const isFreePlan = planType === PlanType.FREE

  const connectorsQuery = useQuery(listConnectors, {})
  const isHubspotConnected = (connectorsQuery.data?.connectors ?? []).some(
    connector => connector.provider === ConnectorProviderEnum.HUBSPOT
  )
  const isLoading = subscriptionQuery.isLoading || connectorsQuery.isLoading
  const hubspotConnMeta = getLatestConnMeta(data?.connectionMetadata?.hubspot)

  const customerId = data?.customerId
  const live = !!data && LIVE_STATUSES.includes(data.status)
  const customerQuery = useQuery(getCustomerById, customerId ? { id: customerId } : skipToken)
  const walletsQuery = useQuery(listCustomerWallets, customerId ? { customerId } : skipToken)
  const receivablesQuery = useQuery(
    getSubscriptionReceivables,
    data && canViewInvoices ? { subscriptionId: data.id } : skipToken
  )
  const upcomingQuery = useQuery(
    getUpcomingInvoice,
    { subscriptionId: data?.id ?? '' },
    { enabled: live && Boolean(data?.currentPeriodStart) }
  )
  const usageQuery = useSubscriptionUsage(live ? data?.id : undefined)
  const othersQuery = useQuery(
    listSubscriptions,
    customerId
      ? { customerId, status: LIVE_STATUSES, pagination: { perPage: 20, page: 0 } }
      : skipToken
  )

  const fees = useMemo<PricedFee[]>(
    () => [
      ...(details?.priceComponents ?? []).map(c => ({ fee: c.fee, period: c.period })),
      ...(details?.addOns ?? []).map(a => ({ fee: a.fee, period: a.period, quantity: a.quantity })),
    ],
    [details?.priceComponents, details?.addOns]
  )
  const metricIds = useMemo(() => fees.flatMap(f => meteredMetricIds(f.fee)), [fees])
  const slotUnits = useMemo(() => fees.flatMap(f => slotUnitsOf(f.fee)), [fees])
  const { units: usageUnits } = useUsageUnits(metricIds)
  const slotCounts = useSlotCounts(data?.id ?? '', slotUnits)

  const allWallets = walletsQuery.data?.wallets ?? []
  const wallets = data ? subscriptionWallets(allWallets, data.currency, fees) : []
  const currencyWallets = wallets.filter(w => !w.creditUnit)
  const creditUnits: Record<string, CreditUnitNames> = Object.fromEntries(
    allWallets.flatMap((w): [string, CreditUnitNames][] =>
      w.creditUnit ? [[w.creditUnit.id, w.creditUnit]] : []
    )
  )
  const minimumSubunit = details?.minimumCommitment?.commitment?.amountSubunit
  const customer = customerQuery.data?.customer
  const receivables = receivablesQuery.data?.receivables
  const paymentMethod = customer
    ? chargedMethodLabel(
        customer.paymentMethods,
        customer.currentPaymentMethodId,
        (receivables?.processingCount ?? 0) > 0
      )
    : undefined
  const others = (othersQuery.data?.subscriptions ?? []).filter(s => s.id !== data?.id)

  const canCancelSubscription =
    !!data &&
    data.status !== SubscriptionStatus.CANCELED &&
    data.status !== SubscriptionStatus.ENDED &&
    data.status !== SubscriptionStatus.ABORTED &&
    data.status !== SubscriptionStatus.ERRORED

  const checkoutTokenMutation = useMutation(generateCheckoutToken, {
    onSuccess: data => {
      window.open(`${window.location.origin}/checkout?token=${data.token}`, '_blank')
    },
    onError: error => toast.error(`Failed to open checkout: ${error.message}`),
  })

  const activateSubscriptionMutation = useMutation(activateSubscription, {
    onSuccess: async () => {
      if (subscriptionId) await invalidateSubscriptionBilling(queryClient, subscriptionId)
    },
    onError: error => toast.error('Failed to activate subscription: ' + error.message),
  })

  if (isLoading || !data || !details) {
    return (
      <DetailPageFrame
        section={{ label: 'Subscriptions', to: `${basePath}/subscriptions` }}
        title="…"
      >
        <div className="flex flex-col gap-2 p-6">
          <Skeleton height={16} width={50} />
          <Skeleton height={44} />
        </div>
      </DetailPageFrame>
    )
  }

  const priceSummary = summarizeSubscriptionPrice({
    currency: data.currency,
    fees,
    minimumSubunit,
    slotCounts,
    creditUnits,
    prepaid: slotItems('subscriptionCredit.live').some(live =>
      live.prepaid(data.id, currencyWallets)
    ),
  })

  const cancellation = details.pendingEvents.find(e => e.eventType === ScheduledEventType.CANCEL)
  const trialing = data.status === SubscriptionStatus.TRIALING
  // A free trial ends on its EndTrial event, else with the period it runs as.
  const freeTrialEndDate =
    trialing && details.trialConfig?.isFree
      ? (details.trialConfig.endsOn ?? data.currentPeriodEnd)
      : undefined
  const freeTrialEnd = freeTrialEndDate ? parseISO(freeTrialEndDate) : undefined
  const ended =
    data.status === SubscriptionStatus.CANCELED ||
    data.status === SubscriptionStatus.ENDED ||
    data.status === SubscriptionStatus.ABORTED
  const range =
    data.currentPeriodStart && data.currentPeriodEnd
      ? formatDateRange(data.currentPeriodStart, data.currentPeriodEnd)
      : undefined
  const upcoming = upcomingQuery.data?.invoice
  const money = (minor: bigint) => formatCurrency(minor, data.currency)
  const nextInvoiceLabel = upcoming ? nextInvoiceTitle(upcoming, trialing).title : 'Next invoice'
  // A plan that bills nothing, now and in what is scheduled: no payment method is missed.
  const planBillsNothing =
    billsNothing(fees, minimumSubunit) &&
    !details.pendingEvents.some(e => e.timeline || e.eventType === ScheduledEventType.PLAN_CHANGE)
  const nothingDue = (isFreePlan || planBillsNothing) && upcoming?.amountDue === 0n

  const paymentTerms = data.chargeAutomatically ? (
    customerQuery.isLoading ? (
      <Skeleton height={16} width={160} />
    ) : paymentMethod ? (
      `Automatic · ${paymentMethod}`
    ) : nothingDue ? (
      'Automatic · no payment method'
    ) : (
      <Tooltip>
        <TooltipTrigger asChild>
          <span className="inline-flex cursor-help items-center gap-1.5">
            <TriangleAlert className="h-3.5 w-3.5 shrink-0 text-warning" />
            Automatic · no payment method
          </span>
        </TooltipTrigger>
        <TooltipContent className="max-w-xs">
          Invoices are charged automatically, but this customer has no payment method on file, so
          they stay unpaid until one is added.
        </TooltipContent>
      </Tooltip>
    )
  ) : (
    [
      'Invoice',
      data.netTerms > 0 ? `net ${data.netTerms}` : 'due on receipt',
      paymentChannel(data.paymentMethodsConfig),
    ].join(' · ')
  )
  const outstanding = outstandingFact(receivables)

  // The key facts: what it earns, what it bills next and how, what is left to collect, and when
  // it renews or ends. Each leads to its detail (a section below, or the invoices).
  const relative = (iso: string) => formatDistanceToNowStrict(parseISO(iso), { addSuffix: true })
  const keyFacts: KeyFact[] = []
  if (!ended) {
    keyFacts.push({
      key: 'mrr',
      label: 'MRR',
      value: money(data.mrrCents),
      meta: live ? 'Monthly recurring revenue' : 'Once it starts',
    })
  }
  if (live && data.currentPeriodStart) {
    const paymentMeta = data.chargeAutomatically ? (
      paymentMethod ? (
        `charged to ${paymentMethod}`
      ) : customerQuery.isLoading ? undefined : nothingDue ? (
        'nothing to charge'
      ) : (
        <span className="inline-flex items-center gap-1 text-warning">
          <TriangleAlert className="size-3 shrink-0" />
          no payment method
        </span>
      )
    ) : upcoming?.dueDate ? (
      `due ${formatShortDay(upcoming.dueDate)}`
    ) : data.netTerms > 0 ? (
      `net ${data.netTerms}`
    ) : (
      'due on receipt'
    )
    keyFacts.push({
      key: 'next-invoice',
      label: nextInvoiceLabel,
      value: upcomingQuery.isLoading ? (
        <Skeleton height={19} width={90} />
      ) : !upcoming ? (
        '—'
      ) : upcoming.notInvoiced ? (
        'None'
      ) : nothingDue && upcoming.total === 0n ? (
        'No charge'
      ) : (
        nextInvoiceAmount(upcoming, money)
      ),
      meta:
        upcoming && !upcoming.notInvoiced ? (
          <>
            {formatShortDay(issueDay(upcoming))}
            {paymentMeta && <> · {paymentMeta}</>}
          </>
        ) : upcoming?.notInvoiced ? (
          'Ends without an invoice'
        ) : undefined,
      onClick: () =>
        document
          .getElementById('next-invoice')
          ?.scrollIntoView({ behavior: 'smooth', block: 'start' }),
      actionLabel: 'Go to the next invoice',
    })
  }
  if (canViewInvoices) {
    const invoicesLink = `${basePath}/invoices?subscription=${encodeURIComponent(data.localId)}`
    const overdue = receivables && receivables.overdueAmount > 0n
    const processing = receivables && receivables.processingAmount > 0n
    keyFacts.push({
      key: 'outstanding',
      label: 'Outstanding',
      value: receivablesQuery.isLoading ? (
        <Skeleton height={19} width={90} />
      ) : !receivables ? (
        '—'
      ) : overdue ? (
        money(receivables.overdueAmount)
      ) : outstanding ? (
        money(receivables.openAmount)
      ) : processing ? (
        money(receivables.processingAmount)
      ) : (
        'All paid'
      ),
      tone: overdue ? 'destructive' : 'default',
      meta: !receivables
        ? receivablesQuery.isError
          ? 'Could not be loaded'
          : undefined
        : overdue
          ? (overdueDetails(receivables, new Date())[0] ?? 'Overdue')
          : outstanding
            ? outstanding.text.split(' · ').slice(1).join(' · ') || 'Open'
            : processing
              ? 'Payment in progress'
              : 'No open invoices',
      to: overdue ? `${invoicesLink}&overdue=true` : invoicesLink,
      actionLabel: overdue ? 'View the overdue invoices' : "View this subscription's invoices",
    })
  }
  {
    const planChange = details.pendingEvents.find(
      e => e.eventType === ScheduledEventType.PLAN_CHANGE
    )
    const term: KeyFact | undefined = ended
      ? {
          key: 'term',
          label: 'Ended',
          value: formatShortDay(data.endDate ?? data.currentPeriodEnd ?? data.startDate),
        }
      : data.status === SubscriptionStatus.PENDING
        ? {
            key: 'term',
            label: 'Starts',
            value: data.pendingCheckout
              ? 'At checkout'
              : formatShortDay(data.billingStartDate ?? data.startDate),
            meta: data.pendingCheckout ? 'Once the customer checks out' : undefined,
          }
        : cancellation
          ? {
              key: 'term',
              label: 'Ends',
              value: formatShortDay(cancellation.scheduledDate),
              meta: `${relative(cancellation.scheduledDate)} · cancellation pending`,
              tone: 'warning',
            }
          : trialing && (freeTrialEndDate ?? data.currentPeriodEnd)
            ? {
                key: 'term',
                label: 'Trial ends',
                value: formatShortDay((freeTrialEndDate ?? data.currentPeriodEnd) as string),
                meta: relative((freeTrialEndDate ?? data.currentPeriodEnd) as string),
              }
            : contractFacts.length > 0
              ? undefined
              : data.endDate
                ? {
                    key: 'term',
                    label: 'Ends',
                    value: formatShortDay(data.endDate),
                    meta: `${relative(data.endDate)} · end of contract`,
                  }
                : data.currentPeriodEnd
                  ? {
                      key: 'term',
                      label: planChange ? planChangeLabel(planChange, data.planId) : 'Renews',
                      value: formatShortDay(planChange?.scheduledDate ?? data.currentPeriodEnd),
                      meta: [
                        relative(planChange?.scheduledDate ?? data.currentPeriodEnd),
                        range && `period ${range}`,
                      ]
                        .filter(Boolean)
                        .join(' · '),
                    }
                  : undefined
    if (term) keyFacts.push(term)
    else if (!ended) keyFacts.push(...contractFacts)
  }

  const canAct = !isExpress
  const canManageWallets = canManageCredit && canAct
  const creditableWallets = canManageWallets ? wallets : []
  const action = canAct
    ? primaryAction({
        status: data.status,
        pendingCheckout: data.pendingCheckout && Boolean(data.checkoutUrl),
        hasWallet: creditableWallets.length > 0,
        isFreePlan: isFreePlan && canManageSubscriptions,
        hasMinimum: Boolean(details.minimumCommitment) && canManageSubscriptions,
      })
    : undefined

  const planFeatures = byUsage(usageQuery.data?.usage ?? [])
  const showUsageLimits = live && planFeatures.length > 0
  const refetchAll = () => {
    void invalidateSubscriptionBilling(queryClient, data.id)
  }

  const primaryButton = (() => {
    switch (action) {
      case 'checkout':
        return data.checkoutUrl ? (
          <CopyToClipboardButton text="Copy checkout link" textToCopy={data.checkoutUrl} />
        ) : null
      case 'add-credit':
        return creditableWallets.length === 1 ? (
          <Button
            variant="primary"
            size="sm"
            hasIcon
            onClick={() => setWalletAction({ action: 'add', wallet: creditableWallets[0] })}
          >
            <Plus size={14} /> Add credit
          </Button>
        ) : (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="primary" size="sm" hasIcon>
                <Plus size={14} /> Add credit <ChevronDown className="h-4 w-4" />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {creditableWallets.map(wallet => (
                <DropdownMenuItem
                  key={wallet.id}
                  onClick={() => setWalletAction({ action: 'add', wallet })}
                >
                  {walletTitle(wallet)}
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        )
      case 'change-plan':
        return (
          <Button variant="primary" size="sm" onClick={() => navigate('change-plan')}>
            Change plan
          </Button>
        )
      case 'amend':
        return (
          <Button variant="primary" size="sm" onClick={() => navigate('amend')}>
            Amend
          </Button>
        )
      default:
        return null
    }
  })()

  return (
    <DetailPageFrame
      section={{ label: 'Subscriptions', to: `${basePath}/subscriptions` }}
      // The status shows once, beside the plan's name in the page's title.
      title={
        <span className="truncate">
          {data.customerName} · {data.planName}
        </span>
      }
      actions={
        // The primary action and the Actions menu, in the top bar as on the other detail pages.
        canAct && (
          <div className="flex items-center gap-2">
            {primaryButton}
            {canManageSubscriptions && (
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button variant="secondary" className="gap-1.5 pr-2" size="sm">
                    Actions <ChevronDown className="h-3.5 w-3.5 text-muted-foreground" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  {!data.activatedAt && data.activationCondition === ActivationCondition.MANUAL && (
                    <DropdownMenuItem
                      onClick={() =>
                        activateSubscriptionMutation.mutate({ subscriptionId: data.id })
                      }
                      disabled={activateSubscriptionMutation.isPending}
                    >
                      <Clock size="16" className="mr-2" />
                      {activateSubscriptionMutation.isPending
                        ? 'Activating...'
                        : 'Activate Subscription'}
                    </DropdownMenuItem>
                  )}
                  {data.pendingCheckout && (
                    <DropdownMenuItem
                      onClick={() => checkoutTokenMutation.mutate({ subscriptionId: data.id })}
                      disabled={checkoutTokenMutation.isPending}
                    >
                      <ExternalLink size="16" className="mr-2" />
                      Open checkout
                    </DropdownMenuItem>
                  )}
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <span>
                        <DropdownMenuItem
                          disabled={!isHubspotConnected}
                          onClick={() => setShowSyncHubspotModal(true)}
                        >
                          Sync to Hubspot
                        </DropdownMenuItem>
                      </span>
                    </TooltipTrigger>
                    {!isHubspotConnected && (
                      <TooltipContent>Hubspot integration not connected</TooltipContent>
                    )}
                  </Tooltip>
                  <DropdownMenuItem onClick={() => setShowEditModal(true)}>
                    <Pencil size="16" className="mr-2" />
                    Edit billing settings
                  </DropdownMenuItem>
                  {moduleActions.map(action => (
                    <DropdownMenuItem
                      key={action.id}
                      onClick={() => setOpenModuleAction(action.id)}
                    >
                      <action.icon size="16" className="mr-2" />
                      {action.label}
                    </DropdownMenuItem>
                  ))}
                  {live && (
                    <DropdownMenuItem onClick={() => navigate('change-plan')}>
                      <ArrowLeftRight size="16" className="mr-2" />
                      Change plan
                    </DropdownMenuItem>
                  )}
                  {live && (
                    <DropdownMenuItem onClick={() => navigate('amend')}>
                      <SlidersHorizontal size="16" className="mr-2" />
                      Amend subscription
                    </DropdownMenuItem>
                  )}
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <span>
                        <DropdownMenuItem
                          disabled={!canCancelSubscription}
                          onClick={() => setShowCancelModal(true)}
                          className="text-destructive focus:text-destructive"
                        >
                          Cancel subscription
                        </DropdownMenuItem>
                      </span>
                    </TooltipTrigger>
                    {!canCancelSubscription && (
                      <TooltipContent>Subscription is already cancelled or ended</TooltipContent>
                    )}
                  </Tooltip>
                </DropdownMenuContent>
              </DropdownMenu>
            )}
          </div>
        )
      }
    >
      {showSyncHubspotModal && (
        <SyncSubscriptionModal
          customerName={data.customerName}
          id={data.id}
          integrationType={IntegrationType.Hubspot}
          onClose={() => setShowSyncHubspotModal(false)}
        />
      )}
      {showCancelModal && (
        <CancelSubscriptionModal
          subscriptionId={data.id}
          customerName={data.customerName}
          planName={data.planName}
          onClose={() => setShowCancelModal(false)}
          onSuccess={refetchAll}
        />
      )}
      {showEditModal && (
        <EditSubscriptionModal
          subscription={data}
          resourceEditable={!data.activatedAt && !ended}
          onClose={() => setShowEditModal(false)}
          onSuccess={refetchAll}
        />
      )}
      {walletAction?.action === 'add' && (
        <AddCreditDialog
          open
          onOpenChange={() => setWalletAction(null)}
          wallet={walletAction.wallet}
          customerCurrency={customer?.currency ?? data.currency}
          paymentMethods={customer?.paymentMethods ?? []}
          defaultPaymentMethodId={customer?.currentPaymentMethodId}
        />
      )}
      {walletAction?.action === 'configure' && (
        <WalletSettingsDialog
          wallet={walletAction.wallet}
          customerCurrency={customer?.currency ?? data.currency}
          paymentMethods={customer?.paymentMethods ?? []}
          onClose={() => setWalletAction(null)}
        />
      )}
      {slotUpdateData && (
        <UpdateSlotModal
          subscriptionId={data.id}
          priceComponentId={slotUpdateData.priceComponentId}
          addOnId={slotUpdateData.addOnId}
          unit={slotUpdateData.unit}
          currentSlots={slotUpdateData.currentSlots}
          unitRate={slotUpdateData.unitRate}
          currency={data.currency}
          minSlots={slotUpdateData.minSlots}
          maxSlots={slotUpdateData.maxSlots}
          onClose={() => setSlotUpdateData(null)}
          onSuccess={() => {
            setSlotUpdateData(null)
            refetchAll()
          }}
        />
      )}
      {slotTransactionsUnit && (
        <SlotTransactionsModal
          subscriptionId={data.id}
          unit={slotTransactionsUnit.unit}
          quantityId={slotTransactionsUnit.quantityId}
          open={true}
          onClose={() => setSlotTransactionsUnit(null)}
        />
      )}

      <DetailColumns>
        <DetailMain>
          <DetailSections>
            {/* The header: the plan and its price, the key facts, then what needs attention. It
                is the first section, so a divider runs under it as between the others. */}
            <div className="flex flex-col gap-4 [&>*:first-child]:mb-0">
              <DetailTitle
                title={data.planName}
                badge={
                  <SubscriptionStatusBadge status={data.status} pastDue={isPastDue(receivables)} />
                }
                subtitle={
                  <>
                    <span className="text-foreground">{priceSummary.headline}</span>
                    {priceSummary.details.map(detail => ` · ${detail}`).join('')}
                  </>
                }
              />
              {keyFacts.length > 0 && <SubscriptionKeyFacts facts={keyFacts} />}
              <SubscriptionAttention
                subscription={data}
                pendingEvents={details.pendingEvents}
                seatUnits={slotUnits}
                wallets={wallets}
                firstInvoiceAmount={trialing ? upcoming?.amountDue : undefined}
                hasPaymentMethod={Boolean(
                  customer?.paymentMethods.some(m => m.id === customer.currentPaymentMethodId)
                )}
                canManageSubscription={canManageSubscriptions && canAct}
                canManageWallets={canManageWallets}
                onAddCredit={wallet => setWalletAction({ action: 'add', wallet })}
                onConfigureWallet={wallet => setWalletAction({ action: 'configure', wallet })}
                onEditBilling={() => setShowEditModal(true)}
                onRefetch={refetchAll}
              />
            </div>

            <SubscriptionCreditSummary
              subscription={data}
              wallets={wallets}
              fees={fees}
              creditUnits={creditUnits}
              pendingCredit={receivables?.pendingCredit ?? []}
              others={others}
              canAddCredit={canManageWallets}
              onAddCredit={wallet => setWalletAction({ action: 'add', wallet })}
            />

            <SubscriptionPricingTerms
              details={details}
              isFreePlan={isFreePlan}
              canManage={canManageSubscriptions && canAct}
              contractTerm={
                data.endDate && contractFacts.length === 0
                  ? formatDateRange(data.startDate, data.endDate)
                  : undefined
              }
              paymentTerms={paymentTerms}
              currentPhase={currentPhase}
              onAmend={
                canManageSubscriptions && canAct && live ? () => navigate('amend') : undefined
              }
              onUpdateSlot={setSlotUpdateData}
              onViewTransactions={setSlotTransactionsUnit}
            />

            {/* Modules' view of the contract over time (the timeline), under today's pricing. */}
            <Slot name="subscriptionDetail.overview" {...moduleContext} />

            <SubscriptionGrantsSection
              subscriptionId={data.id}
              canManage={canManageSubscriptions && canAct}
            />

            {details.minimumCommitment && live && (
              <SubscriptionMinimumProgress subscriptionId={data.id} />
            )}

            {live && data.currentPeriodStart && (
              <SubscriptionNextInvoice
                subscription={data}
                components={details.priceComponents}
                addOns={details.addOns}
                paymentMethod={paymentMethod}
                noPaymentMethod={
                  data.chargeAutomatically &&
                  !paymentMethod &&
                  !nothingDue &&
                  !customerQuery.isLoading
                }
                wallets={wallets}
                hasMinimum={Boolean(details.minimumCommitment)}
                hasMeteredFees={metricIds.length > 0}
                hideWhenFree={isFreePlan}
                units={usageUnits}
                creditUnits={creditUnits}
              />
            )}

            {showUsageLimits && (
              <SubscriptionSectionCard
                title="Usage limits"
                subtitle="Most used first"
                aside={<Slot name="subscriptionDetail.usageLimitsAside" {...moduleContext} />}
              >
                <FeatureUsageList
                  layout="rows"
                  usage={planFeatures}
                  customerId={data.customerId}
                  elapsedPct={usageQuery.data?.cycle?.elapsedPct}
                  freeTrialEnd={freeTrialEnd}
                />
              </SubscriptionSectionCard>
            )}

            <SubscriptionInvoicesTable
              subscriptionLocalId={data.localId}
              chargeAutomatically={data.chargeAutomatically}
              hasMinimum={Boolean(details.minimumCommitment)}
              firstInvoiceDate={
                live ? (upcoming ? issueDay(upcoming) : data.currentPeriodEnd) : undefined
              }
              billsNothing={planBillsNothing}
            />

            {env.entitlementsEnabled && (
              <SubscriptionEntitlementsCard
                subscriptionId={data.id}
                canEdit={has('catalog:manage') && !ended}
              />
            )}
            {/* Modules' sections (e.g. licenses), with the same dividers. */}
            <Slot name="subscriptionDetail.sections" {...moduleContext} />
          </DetailSections>

          {OpenModuleDialog && (
            <OpenModuleDialog {...moduleContext} onClose={() => setOpenModuleAction(undefined)} />
          )}
        </DetailMain>

        <DetailSidebar>
          <DetailSection title="Customer">
            <DetailRow
              label="Customer"
              value={data.customerName}
              link={`${basePath}/customers/${data.customerId}`}
            />
            {data.customerAlias && <DetailRow label="Alias" value={data.customerAlias} />}
            {others.length === 0 ? (
              <DetailRow
                label="Other subscriptions"
                value={
                  <span className="text-muted-foreground">
                    {othersQuery.isLoading ? '…' : 'None'}
                  </span>
                }
              />
            ) : (
              <>
                {others.slice(0, OTHERS_SHOWN).map((other, i) => (
                  <DetailRow
                    key={other.id}
                    label={i === 0 ? 'Other subscriptions' : ''}
                    value={
                      <span className="inline-flex items-center gap-2">
                        {other.planName}
                        <SubscriptionStatusBadge status={other.status} />
                      </span>
                    }
                    link={`${basePath}/subscriptions/${other.id}`}
                  />
                ))}
                {others.length > OTHERS_SHOWN && (
                  <DetailRow
                    label=""
                    value={`+${others.length - OTHERS_SHOWN} more`}
                    link={`${basePath}/customers/${data.customerId}`}
                  />
                )}
              </>
            )}
          </DetailSection>

          <SidebarSeparator />
          <TermSection
            subscription={data}
            pendingEvents={details.pendingEvents}
            canManage={canManageSubscriptions && canAct}
            onUndone={refetchAll}
          />
          <Slot name="subscriptionDetail.sidebar" {...moduleContext} />

          {details.trialConfig && (
            <>
              <SidebarSeparator />
              <SubscriptionTrialSection
                subscription={data}
                trial={details.trialConfig}
                isFreePlan={isFreePlan}
                periods={fees.map(f => f.period)}
                paymentMethod={paymentMethod}
                canManage={canManageSubscriptions && canAct && !ended}
                onCancel={() => setShowCancelModal(true)}
              />
            </>
          )}

          <SidebarSeparator />
          <DetailSection title="Details">
            <DetailRow label="ID" value={<LocalId localId={data.localId} />} />
            <DetailRow
              label="Plan"
              value={data.planName}
              link={`${basePath}/plans/${data.planId}/${data.version}`}
            />
            <DetailRow label="Version" value={data.version} />
            {/* Billing nothing, it follows the customer's currency once there is one (ADR-0028). */}
            <DetailRow
              label="Currency"
              value={
                data.currencyProvisional && !customer?.currency ? 'Not set yet' : data.currency
              }
            />
          </DetailSection>

          <SidebarSeparator />
          <DetailSection title="Billing">
            <DetailRow label="Billing day" value={data.billingDayAnchor} />
            <DetailRow label="Payment" value={paymentTerms} />
            <DetailRow
              label="Auto-advance invoices"
              value={data.autoAdvanceInvoices ? 'Yes' : 'No'}
            />
            {data.invoiceMemo && <DetailRow label="Invoice memo" value={data.invoiceMemo} />}
            {data.purchaseOrder && <DetailRow label="Purchase order" value={data.purchaseOrder} />}
            {(hasResourceTypes || data.resourceId) && (
              <DetailRow
                label="Subscribed for"
                value={<SubscribedForDetail subscription={data} />}
              />
            )}
            {details && (
              <SubscribedForWarnings
                subscription={data}
                warnings={details.warnings}
                metricsNotAttributed={details.metricsNotAttributed}
                plan={planVersionQuery.data?.plan?.plan}
              />
            )}
            <Slot name="subscriptionDetail.billingRows" {...moduleContext} />
          </DetailSection>

          <SidebarSeparator />
          <DetailSection title="Integrations">
            {hubspotConnMeta?.externalId ? (
              <DetailRow
                label="Hubspot ID"
                value={hubspotConnMeta?.externalId}
                externalLink={`https://app.hubspot.com/contacts/${hubspotConnMeta?.externalCompanyId}/deal/${hubspotConnMeta?.externalId}`}
              />
            ) : (
              <span className="text-[13px] text-muted-foreground">None</span>
            )}
          </DetailSection>

          {customPropertyRows.length > 0 && (
            <>
              <SidebarSeparator />
              <DetailSection title="Custom properties">
                {customPropertyRows.map(row => (
                  <DetailRow
                    key={row.key}
                    label={row.label}
                    value={<CustomPropertyValue def={row.def} value={row.raw} />}
                  />
                ))}
              </DetailSection>
            </>
          )}

          <SidebarSeparator />
          <DetailSection title="Activity">
            <EntityActivityTimeline
              entityType="subscription"
              entityId={data.id}
              emptyLabel="No activity yet for this subscription"
              timeline
            />
          </DetailSection>
        </DetailSidebar>
      </DetailColumns>
    </DetailPageFrame>
  )
}

export default Subscription
