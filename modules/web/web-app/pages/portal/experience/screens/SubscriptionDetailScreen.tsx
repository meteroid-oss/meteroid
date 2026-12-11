import { ChevronDown } from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'

import { Slot, slotItems } from '@/edition'
import { AddPaymentMethodDialog } from '@/pages/portal/customer/AddPaymentMethodDialog'
import { PortalAccess } from '@/rpc/api/selfserve/v1/policy_pb'
import {
  TrialConfig_Status,
} from '@/rpc/api/subscriptions/v1/models_pb'
import { PendingEventType } from '@/rpc/portal/subscription/v1/subscription_pb'

import { AskTeam } from '../Contact'
import { UsageChart } from '../UsageChart'
import { usePortalNav } from '../context'
import {
  date,
  feeLabel,
  money,
  priceChangeText,
  priceChangeTitle,
  subStatusBadge,
} from '../format'
import {
  useInvalidatePortal,
  usePortalToken,
  useSubscription,
  useSubscriptionAccess,
} from '../hooks'
import { planPriceShort, subscriptionPriceLabel } from '../planPrice'
import {
  Card,
  CenterState,
  Divider,
  LinkButton,
  Mono,
  PanelCard,
  PButton,
  Pill,
  Spinner,
} from '../primitives'
import {
  afterTrialAmount,
  payInvoiceLabel,
  paymentMethodLabel,
  trialBadge,
  trialEndedOn,
} from '../trial'
import { boundaryDay, customerError } from '../walletFormat'

import { CancelSubscription } from './CancelSubscription'

import type { LineItem } from '@/rpc/api/invoices/v1/models_pb'
import type {
  PortalTrial,
  SubscriptionDetails,
} from '@/rpc/portal/subscription/v1/subscription_pb'

const subtabs = () => [
  { key: 'overview', label: 'Overview' },
  ...slotItems('portal.subscription.tabs'),
  { key: 'preview', label: 'Preview' },
]

const eventLabel = (t: PendingEventType) =>
  t === PendingEventType.CANCEL
    ? 'Cancellation'
    : t === PendingEventType.AMENDMENT
      ? 'Plan amendment'
      : t === PendingEventType.PRICE_CHANGE
        ? 'Price change'
        : 'Plan change'

export const SubscriptionDetailScreen = ({
  subscriptionId,
  onBack,
}: {
  subscriptionId: string
  onBack: () => void
}) => {
  const { currency: portalCurrency } = usePortalNav()
  const [tab, setTab] = useState('overview')
  const [cancelOpen, setCancelOpen] = useState(false)

  const sm = useSubscription(subscriptionId)
  const sub = sm.subscription
  const cancelAccess = useSubscriptionAccess(sub)('cancel')

  if (sm.details.isLoading) {
    return (
      <div style={{ display: 'flex', justifyContent: 'center', padding: 48 }}>
        <Spinner size={20} />
      </div>
    )
  }
  if (!sub) {
    return <CenterState title="Subscription not found" hint="It may have been removed." />
  }

  const currency = sub.currency || portalCurrency
  const headline = sub.planPrice
    ? planPriceShort(sub.planPrice)
    : feeLabel(sub.headlineFee, currency)
  const pending = sub.pendingEvent
  const isCancelScheduled = pending?.eventType === PendingEventType.CANCEL

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 18 }}>
      <LinkButton style={{ color: 'var(--mtp-text-2)', alignSelf: 'flex-start' }} onClick={onBack}>
        <svg
          width="13"
          height="13"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
        >
          <path d="M15 18l-6-6 6-6" />
        </svg>
        All subscriptions
      </LinkButton>

      {/* Header */}
      <div style={{ display: 'flex', alignItems: 'center', gap: 14, flexWrap: 'wrap' }}>
        <div
          style={{
            width: 46,
            height: 46,
            borderRadius: 'var(--mtp-r-ctrl)',
            background: 'var(--mtp-accent-weak)',
            color: 'var(--mtp-accent-ink)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            flex: '0 0 46px',
          }}
        >
          <svg
            width="21"
            height="21"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.9"
          >
            <path d="M4 7h16M4 12h16M4 17h10" />
          </svg>
        </div>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 4, minWidth: 0, flex: 1 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <span style={{ fontSize: 19, fontWeight: 600, letterSpacing: '-0.02em' }}>
              {sub.planName}
            </span>
            <Pill badge={sub.trial ? trialBadge(sub.trial) : subStatusBadge(sub.status)} dot />
          </div>
          <span style={{ fontSize: 13, color: 'var(--mtp-text-2)' }}>
            {headline}
            {isCancelScheduled && pending?.scheduledDate ? (
              <>
                {' · '}
                <span style={{ color: 'var(--mtp-danger)' }}>
                  cancels {date(pending.scheduledDate)}
                </span>
              </>
            ) : sub.contract ? (
              ` · ${sub.contract.autoRenew ? 'renews' : 'ends'} ${date(sub.contract.termEnd)}`
            ) : sub.currentPeriodEnd ? (
              ` · renews ${date(sub.currentPeriodEnd)}`
            ) : (
              ''
            )}
          </span>
        </div>
        <div style={{ display: 'flex', gap: 9 }}>
          <Slot name="portal.subscription.actions" subscription={sub} currency={currency} />
          {!isCancelScheduled && cancelAccess === PortalAccess.ALLOWED && (
            <PButton variant="danger" onClick={() => setCancelOpen(true)}>
              Cancel
            </PButton>
          )}
          {!isCancelScheduled && cancelAccess === PortalAccess.ASK_TEAM && <AskTeam to="cancel" />}
        </div>
      </div>

      {sub.trial && <TrialCard sub={sub} trial={sub.trial} />}

      {/* Pending change banner */}
      {pending && (
        <Card
          pad="14px 18px"
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 12,
            background: 'var(--mtp-surface-2)',
          }}
        >
          <svg
            width="18"
            height="18"
            viewBox="0 0 24 24"
            fill="none"
            stroke="var(--mtp-text-2)"
            strokeWidth="1.9"
          >
            <circle cx="12" cy="12" r="9" />
            <path d="M12 7v5l3 2" />
          </svg>
          {pending.eventType === PendingEventType.PRICE_CHANGE ? (
            <span style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 12.5 }}>
              <span style={{ color: 'var(--mtp-text)' }}>
                <strong>{eventLabel(pending.eventType)}</strong> · {priceChangeTitle(pending)}
              </span>
              {pending.priceChanges.map((line, idx) => (
                <span key={idx} style={{ color: 'var(--mtp-text-2)' }}>
                  {priceChangeText(line, currency)}
                </span>
              ))}
            </span>
          ) : (
            <span style={{ fontSize: 12.5, color: 'var(--mtp-text)' }}>
              {eventLabel(pending.eventType)} scheduled
              {pending.newPlanName ? ` → ${pending.newPlanName}` : ''} for{' '}
              <strong>{date(pending.scheduledDate)}</strong>
            </span>
          )}
          {pending.customerCancellable && (
            <LinkButton
              style={{ marginLeft: 'auto', color: 'var(--mtp-danger)' }}
              onClick={async () => {
                try {
                  await sm.cancelScheduled(pending.id)
                  toast.success(
                    isCancelScheduled ? 'Cancellation undone' : 'Scheduled change canceled'
                  )
                } catch (e) {
                  toast.error(customerError(e, 'Unable to cancel'))
                }
              }}
            >
              {sm.cancelPending
                ? 'Canceling…'
                : isCancelScheduled
                  ? 'Undo cancellation'
                  : 'Cancel this change'}
            </LinkButton>
          )}
        </Card>
      )}

      {/* Sub-tabs */}
      <div style={{ display: 'flex', gap: 24, borderBottom: '1px solid var(--mtp-border)' }}>
        {subtabs().map(t => {
          const active = tab === t.key
          return (
            <button
              key={t.key}
              onClick={() => setTab(t.key)}
              className="mtp-tab"
              style={{
                padding: '10px 0',
                fontSize: 13,
                fontWeight: 500,
                fontFamily: 'inherit',
                cursor: 'pointer',
                background: 'none',
                border: 'none',
                borderBottom: active ? '2px solid var(--mtp-accent-ink)' : '2px solid transparent',
                color: active ? 'var(--mtp-text)' : 'var(--mtp-text-2)',
                marginBottom: -1,
              }}
            >
              {t.label}
            </button>
          )
        })}
      </div>

      {tab === 'overview' && <OverviewTab sub={sub} currency={currency} sm={sm} />}
      {slotItems('portal.subscription.tabs')
        .filter(t => t.key === tab)
        .map(({ key, Tab }) => (
          <Tab key={key} subscription={sub} currency={currency} />
        ))}
      {tab === 'preview' && (
        <PreviewTab sm={sm} currency={currency} subscriptionId={subscriptionId} />
      )}

      <CancelSubscription
        open={cancelOpen}
        onClose={() => setCancelOpen(false)}
        onDone={() => setCancelOpen(false)}
        subscriptionId={subscriptionId}
        planName={sub.planName}
        periodEnd={sub.currentPeriodEnd}
        contractEndsOn={sub.contractEndsOn}
        returnsTo={sub.cancelReturnsTo}
      />
    </div>
  )
}

const Row = ({ label, value, last }: { label: string; value: React.ReactNode; last?: boolean }) => (
  <div
    style={{
      display: 'flex',
      justifyContent: 'space-between',
      alignItems: 'center',
      padding: '11px 0',
      borderBottom: last ? 'none' : '1px solid var(--mtp-border)',
    }}
  >
    <span style={{ fontSize: 12.5, color: 'var(--mtp-text-2)' }}>{label}</span>
    <Mono style={{ fontSize: 12.5, fontWeight: 500 }}>{value}</Mono>
  </div>
)

const TrialCard = ({ sub, trial }: { sub: SubscriptionDetails; trial: PortalTrial }) => {
  const { overview } = usePortalNav()
  const token = usePortalToken()
  const invalidatePortal = useInvalidatePortal()
  const [addOpen, setAddOpen] = useState(false)

  const running = trial.status === TrialConfig_Status.ACTIVE
  const awaitingPayment = trial.status === TrialConfig_Status.AWAITING_PAYMENT
  if (!running && !awaitingPayment) return null

  const after = running
    ? afterTrialAmount(trial.afterTrial, sub.planPrice?.usageBased ?? false)
    : undefined
  const showPaymentMethod = running && sub.onlinePaymentEnabled
  const canAddMethod = Boolean(overview.cardConnectionId || overview.directDebitConnectionId)
  const invoice = awaitingPayment ? trial.invoiceToPay : undefined

  const rows: { label: string; value: React.ReactNode }[] = []
  if (after) rows.push({ label: 'After the trial', value: after })
  if (showPaymentMethod) {
    rows.push({
      label: 'Payment method',
      value: trial.hasPaymentMethod ? (
        paymentMethodLabel(trial)
      ) : (
        <Pill badge={{ label: 'None', tone: 'warn' }} />
      ),
    })
  }
  if (awaitingPayment) rows.push({ label: 'Trial ended', value: date(trialEndedOn(trial)) })
  if (invoice) {
    rows.push({
      label: `Invoice ${invoice.invoiceNumber}`,
      value: `${money(invoice.amountDue, invoice.currency)} due`,
    })
  }

  const addMethod = showPaymentMethod && !trial.hasPaymentMethod && canAddMethod
  if (rows.length === 0 && !addMethod) return null

  return (
    <Card pad="6px 18px 14px">
      {rows.map((row, i) => (
        <Row
          key={row.label}
          label={row.label}
          value={row.value}
          last={i === rows.length - 1 && !addMethod && !invoice}
        />
      ))}
      {(addMethod || invoice) && (
        <div style={{ display: 'flex', gap: 9, marginTop: 12 }}>
          {addMethod && <PButton onClick={() => setAddOpen(true)}>Add payment method</PButton>}
          {invoice && (
            <PButton
              onClick={() =>
                window.open(`/portal/invoice-payment/${invoice.invoiceId}?token=${token}`, '_blank')
              }
            >
              {payInvoiceLabel(invoice)}
            </PButton>
          )}
        </div>
      )}
      {addMethod && (
        <AddPaymentMethodDialog
          open={addOpen}
          onOpenChange={setAddOpen}
          cardConnectionId={overview.cardConnectionId}
          directDebitConnectionId={overview.directDebitConnectionId}
          onSuccess={() => void invalidatePortal()}
        />
      )}
    </Card>
  )
}

const OverviewTab = ({
  sub,
  currency,
  sm,
}: {
  sub: SubscriptionDetails
  currency: string
  sm: ReturnType<typeof useSubscription>
}) => {
  const inv = sm.upcomingInvoice
  // Credit other pending invoices share is an estimate, and so is what is left to pay.
  const approx = inv?.creditEstimateShared ? '≈ ' : ''
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      <div
        style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 16 }}
        className="mtp-two-col"
      >
        <Card>
          <span style={{ fontSize: 13.5, fontWeight: 600 }}>Plan summary</span>
          <div style={{ marginTop: 10 }}>
            <Row label="Plan" value={sub.planName} />
            <Row
              label="Price"
              value={subscriptionPriceLabel(sub.headlineFee, sub.planPrice, currency)}
            />
            <Row
              label="Status"
              value={(sub.trial ? trialBadge(sub.trial) : subStatusBadge(sub.status)).label}
            />
            {sub.contract ? (
              <>
                <Row
                  label={sub.contract.autoRenew ? 'Renews on' : 'Ends on'}
                  value={date(sub.contract.termEnd)}
                  last={!sub.contract.optOutDeadline}
                />
                {sub.contract.optOutDeadline && (
                  <Row label="Cancel before" value={date(sub.contract.optOutDeadline)} last />
                )}
              </>
            ) : (
              <Row
                label="Renews"
                value={sub.currentPeriodEnd ? date(sub.currentPeriodEnd) : '—'}
                last
              />
            )}
          </div>
        </Card>
        <Card>
          <span style={{ fontSize: 13.5, fontWeight: 600 }}>Next invoice</span>
          {sm.isUpcomingLoading ? (
            <div style={{ padding: 16 }}>
              <Spinner size={16} />
            </div>
          ) : sm.isUpcomingError ? (
            <p style={{ fontSize: 12.5, color: 'var(--mtp-text-3)', marginTop: 12 }}>
              The next invoice is unavailable right now.
            </p>
          ) : inv ? (
            <div style={{ marginTop: 10 }}>
              <Row label="Period" value={`${date(inv.periodStart)} – ${date(inv.periodEnd)}`} />
              <Row label="Subtotal" value={money(inv.subtotal, inv.currency)} />
              {inv.discount > 0n && (
                <Row label="Discount" value={`−${money(inv.discount, inv.currency)}`} />
              )}
              {inv.promotionalCredits > 0n && (
                <Row
                  label="Free credit"
                  value={`${approx}−${money(inv.promotionalCredits, inv.currency)}`}
                />
              )}
              <Row label="Tax" value={money(inv.taxAmount, inv.currency)} />
              {/* The amount due is the total less the credit applied, never below zero. */}
              {inv.total > inv.amountDue && (
                <Row
                  label="Paid with credit"
                  value={`${approx}−${money(inv.total - inv.amountDue, inv.currency)}`}
                />
              )}
              <Row
                label="Total due"
                value={`${approx}${money(inv.amountDue, inv.currency)}`}
                last
              />
              {inv.creditEstimateShared && inv.billedFirst.length > 0 && (
                <p style={{ fontSize: 12, color: 'var(--mtp-text-3)', margin: '10px 0 0' }}>
                  Your credit is shared:{' '}
                  {inv.billedFirst
                    .map(
                      first =>
                        `${first.planName ?? 'an earlier invoice'} bills first, on ${boundaryDay(first.invoiceDate)}`
                    )
                    .join(' · ')}
                </p>
              )}
            </div>
          ) : (
            <p style={{ fontSize: 12.5, color: 'var(--mtp-text-3)', marginTop: 12 }}>
              No upcoming invoice.
            </p>
          )}
        </Card>
      </div>
      {sub.contract && sub.contract.milestones.length > 0 && (
        <Card>
          <span style={{ fontSize: 13.5, fontWeight: 600 }}>Payment schedule</span>
          <div style={{ marginTop: 10 }}>
            {sub.contract.milestones.map((milestone, i, all) => (
              <Row
                key={`${milestone.label}-${i}`}
                label={milestone.label}
                value={`${money(milestone.amountSubunit, currency)} · ${
                  milestone.billed
                    ? 'Billed'
                    : milestone.dueOn
                      ? date(milestone.dueOn)
                      : 'Not due yet'
                }`}
                last={i === all.length - 1}
              />
            ))}
          </div>
        </Card>
      )}
      <Slot name="portal.subscription.sections" subscription={sub} currency={currency} />
    </div>
  )
}

/** One upcoming-invoice line, with an expandable daily-usage chart for metered charges. */
const PreviewLineRow = ({
  item,
  currency,
  subscriptionId,
  last,
}: {
  item: LineItem
  currency: string
  subscriptionId: string
  last: boolean
}) => {
  const [showUsage, setShowUsage] = useState(false)
  const metered = !!item.metricId
  return (
    <div
      style={{
        padding: '11px 0',
        borderBottom: last ? 'none' : '1px solid var(--mtp-border)',
      }}
    >
      <div
        style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12 }}
      >
        <span style={{ fontSize: 13, color: 'var(--mtp-text)' }}>{item.name}</span>
        <Mono style={{ fontSize: 12.5, color: 'var(--mtp-text-2)', whiteSpace: 'nowrap' }}>
          {money(item.subtotal, currency)}
        </Mono>
      </div>
      {metered && (
        <div style={{ marginTop: 8 }}>
          <button
            type="button"
            onClick={() => setShowUsage(s => !s)}
            className="mtp-link"
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: 5,
              fontSize: 12,
              fontWeight: 500,
              color: 'var(--mtp-text-2)',
              background: 'none',
              border: 'none',
              padding: 0,
              cursor: 'pointer',
            }}
          >
            <ChevronDown
              size={13}
              style={{
                transition: 'transform 0.15s',
                transform: showUsage ? 'none' : 'rotate(-90deg)',
              }}
            />
            {showUsage ? 'Hide daily usage' : 'Show daily usage'}
          </button>
          {showUsage && (
            <div style={{ marginTop: 10 }}>
              <UsageChart
                subscriptionId={subscriptionId}
                metricId={item.metricId!}
                startDate={item.startDate || undefined}
                endDate={item.endDate || undefined}
                groupByDimensions={
                  Object.keys(item.groupByDimensions).length > 0
                    ? item.groupByDimensions
                    : undefined
                }
              />
            </div>
          )}
        </div>
      )}
    </div>
  )
}

const PreviewTab = ({
  sm,
  currency,
  subscriptionId,
}: {
  sm: ReturnType<typeof useSubscription>
  currency: string
  subscriptionId: string
}) => {
  const inv = sm.upcomingInvoice
  if (sm.isUpcomingLoading)
    return (
      <div style={{ padding: 32, display: 'flex', justifyContent: 'center' }}>
        <Spinner size={18} />
      </div>
    )
  if (sm.isUpcomingError)
    return (
      <CenterState
        title="Preview unavailable"
        hint="This cycle's charges can't be computed right now. Try again in a few minutes."
      />
    )
  if (!inv || inv.lineItems.length === 0)
    return (
      <CenterState
        title="Nothing to preview"
        hint="Charges for the current cycle will appear here as they accrue."
      />
    )
  return (
    <PanelCard
      title="This cycle"
      action={
        <span style={{ fontSize: 12, color: 'var(--mtp-text-3)' }}>
          {date(inv.periodStart)} – {date(inv.periodEnd)}
        </span>
      }
    >
      <div style={{ padding: '4px 20px 8px' }}>
        {inv.lineItems.map((li, i) => (
          <PreviewLineRow
            key={li.id || i}
            item={li}
            currency={currency}
            subscriptionId={subscriptionId}
            last={i === inv.lineItems.length - 1}
          />
        ))}
      </div>
      <Divider />
      <div
        style={{
          display: 'flex',
          justifyContent: 'space-between',
          padding: '13px 20px',
          background: 'var(--mtp-surface-2)',
        }}
      >
        <span style={{ fontSize: 13, color: 'var(--mtp-text-2)' }}>Estimated total</span>
        <Mono style={{ fontSize: 15, fontWeight: 600 }}>{money(inv.total, inv.currency)}</Mono>
      </div>
    </PanelCard>
  )
}

