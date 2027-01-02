import { timestampDate } from '@bufbuild/protobuf/wkt'
import { createConnectQueryKey } from '@connectrpc/connect-query'
import {
  Button,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Skeleton,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  cn,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { formatDistanceToNow } from 'date-fns'
import { ChevronDown, MoreVertical, RefreshCw, Settings2, WalletCards } from 'lucide-react'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'

import { ToolbarSelect } from '@/components/layouts/ListPageLayout'
import { Slot, slotItems } from '@/edition'
import { BalanceLagNote } from '@/features/credit/AccessCheckNote'
import { AddCreditDialog } from '@/features/credit/AddCreditDialog'
import { CreateWalletDialog } from '@/features/credit/CreateWalletDialog'
import { CreditGrantsTable } from '@/features/credit/CreditGrantsTable'
import { CreditGroupsList } from '@/features/credit/CreditGroupsList'
import { CustomerLedgerTable } from '@/features/credit/CustomerLedgerTable'
import { RemoveCreditDialog } from '@/features/credit/RemoveCreditDialog'
import { WalletBalanceSummary } from '@/features/credit/WalletBalanceSummary'
import { WalletSettingsDialog, hasWalletSettings } from '@/features/credit/WalletSettingsDialog'
import { WalletSinceRow } from '@/features/credit/WalletSinceRow'
import { WalletStatusBadge } from '@/features/credit/WalletStatusBadge'
import { WalletUsageChart } from '@/features/credit/WalletUsageChart'
import { walletTitle } from '@/features/credit/format'
import { invalidateWallets } from '@/features/credit/labels'
import { dailyUsageTotal, walletDailyUsageInput } from '@/features/credit/usageChartData'
import { useCustomerWallets } from '@/features/credit/useCustomerWallets'
import { useLiveSubscriptions } from '@/features/credit/useLiveSubscriptions'
import { MAX_FUNDING_SUBSCRIPTIONS, useWalletPeriods } from '@/features/credit/useWalletPeriods'
import { periodCreditGranted, periodUtilization } from '@/features/credit/walletPeriodUsage'
import {
  AddButton,
  FRAME_RULE_ABOVE,
  FrameEmptyState,
  FrameGroup,
  TabFrame,
  TabSection,
} from '@/features/customers/cards/TabSection'
import { CONTAINER, QUIET_BUTTON, ROW_MENU } from '@/features/pricing/lines/editorStyles'
import { useResourceChips } from '@/features/resources/hooks'
import { PeriodUsageBar } from '@/features/subscriptions/PeriodUsageBar'
import { useCustomerCalendar } from '@/hooks/useCustomerCalendar'
import { useQuery } from '@/lib/connectrpc'
import { parseAndFormatDateTime } from '@/lib/utils/date'
import {
  getCustomerCreditActivity,
  listWalletDailyUsageCost,
} from '@/rpc/api/wallets/v1/wallets-WalletsService_connectquery'

import type { CustomerWalletLive } from '@/edition/types'
import type { ActivityState } from '@/features/credit/CreditGrantsTable'
import type {
  FundingSubscription,
  WalletPeriod,
  WalletPeriodsStatus,
} from '@/features/credit/useWalletPeriods'
import type { CustomerPaymentMethod } from '@/rpc/api/customers/v1/models_pb'
import type {
  CreditGrant,
  GrantActivity,
  Wallet,
  WalletActivity,
} from '@/rpc/api/wallets/v1/models_pb'
import type { DescMethodUnary } from '@bufbuild/protobuf'

type Props = {
  customerId: string
  /** Unset until the customer is first billed: a paid subscription, an invoice, wallet credit. */
  currency?: string
  canManage: boolean
  paymentMethods: CustomerPaymentMethod[]
  defaultPaymentMethodId?: string
}

type Action = 'add' | 'configure'

// The ledger shows its latest movements; the whole statement opens in a dialog.
const LEDGER_PREVIEW_ROWS = 5

type WalletTab = 'activity' | 'grants' | 'summary'

const ALL_SUBSCRIPTIONS = '__all__'

// Usage figures the wallet queries do not cover, refetched with them.
const USAGE_QUERIES: DescMethodUnary[] = [listWalletDailyUsageCost]

// Without a module's live view, nothing is estimated: the ledger figures show.
const noScopedBalance: CustomerWalletLive['useScopedBalance'] = () => undefined
const noProjection: CustomerWalletLive['useProjection'] = () => undefined

export const CustomerWalletsPanel = ({
  customerId,
  currency = '',
  canManage,
  paymentMethods,
  defaultPaymentMethodId,
}: Props) => {
  const query = useCustomerWallets(customerId)
  // 'add-credit' opens the wallet for the credit chosen, then adds credit to it.
  const [creating, setCreating] = useState<'wallet' | 'add-credit' | null>(null)
  const [action, setAction] = useState<{ action: Action; wallet: Wallet } | null>(null)
  const [removal, setRemoval] = useState<{ wallet: Wallet; grant: CreditGrant } | null>(null)
  const [selectedId, setSelectedId] = useState<string>()
  const [scopeId, setScopeId] = useState<string>()

  // A wallet opened here is the one shown next.
  const knownWallets = useRef<Set<string> | undefined>(undefined)
  useEffect(() => {
    const ids = (query.data?.wallets ?? []).map(wallet => wallet.id)
    if (!query.data) return
    const opened = knownWallets.current && ids.find(id => !knownWallets.current?.has(id))
    if (opened) setSelectedId(opened)
    knownWallets.current = new Set(ids)
  }, [query.data])

  const { periods, status: periodsStatus } = useWalletPeriods(
    customerId,
    query.data?.wallets ?? [],
    !!query.data
  )
  const liveSubscriptions = useLiveSubscriptions(customerId)
  const liveSubscriptionCount = liveSubscriptions.length
  const scope =
    liveSubscriptionCount > 1 && liveSubscriptions.some(s => s.id === scopeId) ? scopeId : undefined
  // With a subscription chosen, the totals count the credit it can spend.
  const activityQuery = useQuery(getCustomerCreditActivity, { customerId, subscriptionId: scope })
  const grantActivity = useMemo(
    () =>
      new Map<string, GrantActivity>(
        (activityQuery.data?.wallets ?? []).flatMap(wallet =>
          wallet.grants.map(grant => [grant.creditGrantId, grant] as const)
        )
      ),
    [activityQuery.data]
  )
  const unbilledByGrant = useMemo(
    () =>
      new Map(
        [...grantActivity].map(([grantId, activity]) => [grantId, activity.unbilled] as const)
      ),
    [grantActivity]
  )
  const chips = useResourceChips(customerId)
  const scopeLabels = useMemo(
    () =>
      new Map(
        liveSubscriptions.flatMap(subscription =>
          subscription.resourceId
            ? [[subscription.id, chips.get(subscription.resourceId) ?? 'a resource'] as const]
            : []
        )
      ),
    [liveSubscriptions, chips]
  )
  const subscriptionLabel = (subscriptionId: string) => {
    const plan =
      liveSubscriptions.find(subscription => subscription.id === subscriptionId)?.planName ??
      'Subscription'
    const filter = scopeLabels.get(subscriptionId)
    return filter ? `${plan} (${filter})` : plan
  }
  const queryClient = useQueryClient()
  const refresh = () =>
    Promise.all([
      invalidateWallets(queryClient),
      ...USAGE_QUERIES.map(schema =>
        queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({ schema, cardinality: undefined }),
        })
      ),
    ])

  if (query.isLoading) return <Skeleton height={220} />
  if (query.isError) {
    return (
      <TabFrame>
        <div role="alert">
          <FrameEmptyState
            tone="destructive"
            title="The credit could not be loaded."
            action={
              <Button variant="secondary" size="sm" onClick={() => void query.refetch()}>
                Retry
              </Button>
            }
          />
        </div>
      </TabFrame>
    )
  }
  const wallets = query.data?.wallets ?? []
  const wallet = wallets.find(w => w.id === selectedId) ?? wallets[0]
  const close = () => setAction(null)
  const live = wallet?.live
  const updatedAt =
    live?.asOf && !live.stale ? timestampDate(live.asOf) : new Date(query.dataUpdatedAt)

  return (
    <div className="flex flex-col gap-10">
      {(wallets.length > 1 || liveSubscriptionCount > 1) && (
        // What the tab shows (the wallet, one subscription's view), as a list's toolbar. The
        // actions sit in the wallet's own heading row below.
        <div className="-mb-6 flex flex-wrap items-center justify-between gap-2">
          <div className="-ml-2 flex flex-wrap items-center gap-1">
            {wallets.length > 1 && (
              <ToolbarSelect
                label="Wallet"
                value={wallet?.id}
                onChange={setSelectedId}
                options={wallets.map(w => ({ value: w.id, label: walletTitle(w) }))}
              />
            )}
            {liveSubscriptionCount > 1 && (
              <ToolbarSelect
                label="Subscription"
                value={scope ?? ALL_SUBSCRIPTIONS}
                onChange={value => setScopeId(value === ALL_SUBSCRIPTIONS ? undefined : value)}
                options={[
                  { value: ALL_SUBSCRIPTIONS, label: 'All' },
                  ...liveSubscriptions.map(subscription => ({
                    value: subscription.id,
                    label: subscriptionLabel(subscription.id),
                  })),
                ]}
              />
            )}
          </div>
        </div>
      )}
      {!wallet ? (
        <TabSection title="Credit">
          <TabFrame>
            <FrameEmptyState
              icon={WalletCards}
              title="No credit yet"
              description={
                canManage
                  ? 'Add credit to start a balance.'
                  : 'Credit notes, credit purchases and grants start a balance.'
              }
              action={
                canManage && (
                  <AddButton label="Add credit" onClick={() => setCreating('add-credit')} />
                )
              }
            />
          </TabFrame>
        </TabSection>
      ) : (
        <WalletCard
          key={wallet.id}
          wallet={wallet}
          scope={scope}
          grantActivity={grantActivity}
          unbilledByGrant={unbilledByGrant}
          activity={activityQuery.data?.wallets.find(a => a.walletId === wallet.id)}
          activityState={
            activityQuery.isLoading ? 'loading' : activityQuery.isError ? 'error' : 'ready'
          }
          period={periods.get(wallet.id)}
          periodsStatus={periodsStatus}
          liveSubscriptionCount={liveSubscriptionCount}
          canManage={canManage}
          paymentMethods={paymentMethods}
          scopeLabels={scopeLabels}
          subscriptionLabel={subscriptionLabel}
          onAction={next => setAction({ action: next, wallet })}
          onRemove={grant => setRemoval({ wallet, grant })}
          onNewWallet={() => setCreating('wallet')}
          updated={
            <UpdatedStamp
              at={updatedAt}
              refreshing={query.isFetching}
              onRefresh={() => void refresh()}
            />
          }
        />
      )}
      {wallet && <BalanceLagNote className="-mt-6 text-faint-foreground" />}
      {wallets.length > 1 && <AllWalletsLedger customerId={customerId} />}
      {creating && (
        <CreateWalletDialog
          open
          onOpenChange={open => !open && setCreating(null)}
          customerId={customerId}
          currency={currency}
          onCreated={
            creating === 'add-credit'
              ? created => {
                  setCreating(null)
                  setSelectedId(created.id)
                  setAction({ action: 'add', wallet: created })
                }
              : undefined
          }
        />
      )}
      {action?.action === 'add' && (
        <AddCreditDialog
          open
          onOpenChange={close}
          wallet={action.wallet}
          customerCurrency={currency}
          paymentMethods={paymentMethods}
          defaultPaymentMethodId={defaultPaymentMethodId}
        />
      )}
      {action?.action === 'configure' && (
        <WalletSettingsDialog
          wallet={action.wallet}
          customerCurrency={currency}
          paymentMethods={paymentMethods}
          defaultPaymentMethodId={defaultPaymentMethodId}
          onClose={close}
        />
      )}
      {removal && (
        <RemoveCreditDialog
          open
          onOpenChange={() => setRemoval(null)}
          wallet={removal.wallet}
          grant={removal.grant}
        />
      )}
    </div>
  )
}

/** When the figures shown were computed, and a way to fetch them again. */
const UpdatedStamp = ({
  at,
  refreshing,
  onRefresh,
}: {
  at: Date
  refreshing: boolean
  onRefresh: () => void
}) => {
  const [, tick] = useState(0)
  useEffect(() => {
    const timer = setInterval(() => tick(n => n + 1), 30_000)
    return () => clearInterval(timer)
  }, [])
  return (
    <div className="flex items-center gap-1 text-xs text-muted-foreground">
      <span title={parseAndFormatDateTime(at.toISOString())}>
        Updated {formatDistanceToNow(at, { addSuffix: true })}
      </span>
      <Button
        size="icon"
        variant="ghost"
        className="h-7 w-7 text-muted-foreground hover:text-foreground"
        aria-label="Refresh"
        disabled={refreshing}
        onClick={onRefresh}
      >
        <RefreshCw size={13} className={cn(refreshing && 'animate-spin')} />
      </Button>
    </div>
  )
}

const WalletCard = ({
  wallet,
  scope,
  grantActivity,
  unbilledByGrant,
  activity,
  activityState,
  period,
  periodsStatus,
  liveSubscriptionCount,
  canManage,
  paymentMethods,
  scopeLabels,
  subscriptionLabel,
  onAction,
  onRemove,
  onNewWallet,
  updated,
}: {
  wallet: Wallet
  /** The subscription whose credit is shown: its own and the customer-wide credit. */
  scope?: string
  grantActivity: Map<string, GrantActivity>
  unbilledByGrant: Map<string, bigint>
  activity?: WalletActivity
  activityState: ActivityState
  period?: WalletPeriod
  periodsStatus: WalletPeriodsStatus
  liveSubscriptionCount: number
  canManage: boolean
  paymentMethods: CustomerPaymentMethod[]
  scopeLabels: Map<string, string>
  subscriptionLabel: (subscriptionId: string) => string
  onAction: (action: Action) => void
  onRemove: (grant: CreditGrant) => void
  onNewWallet: () => void
  /** When the figures are from, with a refresh: first in the heading's actions. */
  updated: ReactNode
}) => {
  const [tab, setTab] = useState<WalletTab>('activity')
  const title = walletTitle(wallet)
  // The title and the balance name the credit unit: amounts below them print bare.
  const local = useMemo(() => ({ ...wallet, bareUnit: true }), [wallet])
  const scoped = useMemo(() => {
    const inScope = (subscriptionId?: string) =>
      !scope || !subscriptionId || subscriptionId === scope
    return {
      ...local,
      grants: local.grants.filter(grant => inScope(grant.subscriptionId)),
      groups: local.groups.filter(group => inScope(group.subscriptionId)),
    }
  }, [local, scope])
  const funding = (period?.subscriptions ?? []).filter(s => !scope || s.id === scope)
  const live = slotItems('customerWallet.live')[0]
  const useScopedBalance = live?.useScopedBalance ?? noScopedBalance
  const scopeBalance = useScopedBalance(wallet, scope)
  // Without a live estimate, what the subscription can spend is its own and the customer-wide
  // credit on account.
  const spendable = live
    ? scopeBalance?.balance
    : scoped.groups.reduce((sum, group) => sum + group.available, 0n)
  const showGroups = scoped.groups.length > 0
  const showPeriod = !!wallet.live && !wallet.live.stale
  const usage =
    showPeriod &&
    (periodsStatus === 'ready' ? (
      period &&
      funding.length > 0 && (
        <WalletPeriodUsage
          wallet={scoped}
          subscriptions={funding}
          scope={scope}
          subscriptionLabel={subscriptionLabel}
        />
      )
    ) : periodsStatus === 'loading' ? null : (
      <PeriodUsageUnavailable reason={periodsStatus} />
    ))
  return (
    <>
      <TabSection
        title={
          <span className="flex items-center gap-2">
            {title}
            <WalletStatusBadge status={wallet.status} stale={!!wallet.live?.stale} />
          </span>
        }
        actions={
          <>
            {updated}
            {canManage && (
              <>
                <DropdownMenu modal={false}>
                  <DropdownMenuTrigger asChild>
                    <button type="button" aria-label={`${title} options`} className={ROW_MENU}>
                      <MoreVertical size={14} />
                    </button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    {hasWalletSettings(wallet) && (
                      <DropdownMenuItem onSelect={() => onAction('configure')}>
                        <Settings2 size={14} className="mr-2" />
                        {title} settings
                      </DropdownMenuItem>
                    )}
                    <DropdownMenuItem onSelect={onNewWallet}>
                      <WalletCards size={14} className="mr-2" />
                      New wallet
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
                <AddButton label="Add credit" onClick={() => onAction('add')} />
              </>
            )}
          </>
        }
      >
        {/* One frame: the balance on its own row; under it the figures with a bar (the period's
            usage, what the modules add such as the automatic top-up) side by side on one axis, or
            full width when there is one; then the credit by kind under its subhead. */}
        <TabFrame>
          <div className={FRAME_RULE_ABOVE}>
            <div className="px-3.5 py-4">
              <WalletBalanceSummary
                wallet={wallet}
                scoped={
                  scope && spendable !== undefined
                    ? { balance: spendable, subscription: subscriptionLabel(scope) }
                    : undefined
                }
                notes={live?.notes(wallet)}
              />
            </div>
          </div>
          <div className={cn(FRAME_RULE_ABOVE, BAR_ROW)}>
            {usage}
            <Slot
              name="customerWallet.sections"
              wallet={local}
              paymentMethods={paymentMethods}
              canConfigure={canManage}
            />
          </div>
          {showGroups && (
            <FrameGroup label="Credit by kind">
              <CreditGroupsList
                groups={scoped.groups}
                denomination={local}
                scopeLabels={scopeLabels}
                unbilledByGrant={unbilledByGrant}
                activityState={activityState}
              />
            </FrameGroup>
          )}
        </TabFrame>
      </TabSection>
      {periodsStatus === 'ready' && funding.length > 0 && (
        <WalletUsageChart wallet={local} scope={scope} />
      )}
      <Tabs value={tab} onValueChange={value => setTab(value as WalletTab)}>
        <TabSection title="Ledger">
          <TabsList variant="underline" className="w-full" aria-label={`${title} details`}>
            <TabsTrigger value="activity">Activity</TabsTrigger>
            <TabsTrigger value="grants">Grants</TabsTrigger>
            <TabsTrigger value="summary">Summary</TabsTrigger>
          </TabsList>
          <TabsContent value="activity" className="mt-0">
            <CustomerLedgerTable
              customerId={wallet.customerId}
              wallet={wallet}
              scope={scope ? { subscriptionId: scope, balance: scopeBalance } : undefined}
              limit={LEDGER_PREVIEW_ROWS}
            />
          </TabsContent>
          <TabsContent value="grants" className="mt-0">
            <CreditGrantsTable
              wallet={scoped}
              scope={scope}
              activity={grantActivity}
              activityState={activityState}
              liveSubscriptionCount={liveSubscriptionCount}
              canManage={canManage}
              onRemove={onRemove}
              scopeLabels={scopeLabels}
            />
          </TabsContent>
          <TabsContent value="summary" className="mt-0">
            <div className={cn(CONTAINER, 'p-4')}>
              <WalletSinceRow
                wallet={local}
                activity={activity}
                activityState={activityState}
                period={period && { ...period, subscriptions: funding }}
                periodsStatus={periodsStatus}
              />
            </div>
          </TabsContent>
        </TabSection>
      </Tabs>
    </>
  )
}

/** Every wallet's movements in one statement, folded away: each wallet's card has its own. */
const AllWalletsLedger = ({ customerId }: { customerId: string }) => {
  const [open, setOpen] = useState(false)
  return (
    <Collapsible open={open} onOpenChange={setOpen}>
      <TabSection
        title="All credit activity"
        actions={
          <CollapsibleTrigger asChild>
            <Button variant="ghost" size="sm" hasIcon className={cn('h-7', QUIET_BUTTON)}>
              <ChevronDown size={14} className={cn('transition-transform', open && 'rotate-180')} />
              {open ? 'Hide' : 'Show'}
            </Button>
          </CollapsibleTrigger>
        }
      >
        <CollapsibleContent>
          <CustomerLedgerTable customerId={customerId} limit={LEDGER_PREVIEW_ROWS} />
        </CollapsibleContent>
      </TabSection>
    </Collapsible>
  )
}

/** The figures with a bar under the balance: side by side from lg (a hairline between, equal
 * width, the bars on one line at the cells' feet), stacked below. One alone takes the row. */
const BAR_ROW = cn(
  'flex flex-col empty:hidden lg:flex-row',
  '[&>*]:flex [&>*]:min-w-0 [&>*]:flex-1 [&>*]:flex-col [&>*>:last-child]:mt-auto',
  '[&>*+*]:border-t-[0.5px] [&>*+*]:border-foreground/[0.08] lg:[&>*+*]:border-l-[0.5px] lg:[&>*+*]:border-t-0'
)

/** A cell of `BAR_ROW`. */
const USAGE_CELL = 'px-3.5 py-4'

/** Why the wallet's usage this period is not shown: a partial sum would read as the total. */
const PeriodUsageUnavailable = ({ reason }: { reason: 'too-many' | 'error' }) => (
  <p className={cn(USAGE_CELL, 'text-xs text-muted-foreground')}>
    {reason === 'too-many'
      ? `Usage this period is not shown for customers with more than ${MAX_FUNDING_SUBSCRIPTIONS} live subscriptions.`
      : 'Usage this period could not be loaded. Reload the page to try again.'}
  </p>
)

/** The usage so far this period of every subscription drawing on the wallet (or of `scope`), as
 * the server prices it for the chart below, and its projection as the server's outlooks state it.
 * Measured against the credit granted this period when the plan grants some. */
const WalletPeriodUsage = ({
  wallet,
  subscriptions,
  scope,
  subscriptionLabel,
}: {
  wallet: Wallet & { bareUnit?: boolean }
  subscriptions: FundingSubscription[]
  scope?: string
  subscriptionLabel: (subscriptionId: string) => string
}) => {
  const subscriptionIds = subscriptions.map(subscription => subscription.id)
  const usage = useQuery(listWalletDailyUsageCost, walletDailyUsageInput(wallet, scope, 'current'))
  const useProjection = slotItems('customerWallet.live')[0]?.useProjection ?? noProjection
  const projection = useProjection({ wallet, subscriptionIds, subscriptionLabel })
  const { today } = useCustomerCalendar(wallet.customerId)
  if (usage.isError) return <PeriodUsageUnavailable reason="error" />
  if (!usage.data || !today) return null
  const used = dailyUsageTotal(usage.data.rows)
  const since = subscriptions.map(subscription => subscription.start).sort()[0]
  const credit = periodCreditGranted(wallet.grants, since, today, scope)
  const utilization = periodUtilization(used, credit)
  // An idle wallet shows no bar: an empty one reads as noise.
  if (used === 0n && !projection?.projected && !utilization) return null
  const end = subscriptions[0].end
  return (
    // The bar's block fills the cell, its bar at the foot: on one line with the cell beside it.
    <div className={cn(USAGE_CELL, '[&>*]:flex-1 [&>*>:last-child]:mt-auto')}>
      <PeriodUsageBar
        available={
          scope ? wallet.groups.reduce((sum, group) => sum + group.available, 0n) : wallet.available
        }
        used={used}
        projection={projection}
        denomination={wallet}
        resetsOn={subscriptions.every(subscription => subscription.end === end) ? end : undefined}
        note={wallet.creditUnit ? undefined : 'excl. tax'}
        utilization={utilization && { ...utilization, added: credit.added }}
        stacked
      />
    </div>
  )
}
