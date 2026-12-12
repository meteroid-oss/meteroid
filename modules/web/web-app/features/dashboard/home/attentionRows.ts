import { timestampDate } from '@bufbuild/protobuf/wkt'
import { differenceInCalendarDays } from 'date-fns'

import {
  formatCount,
  moneyFormatter,
  plural,
  relativeDay,
  timeOrDay,
} from '@/features/dashboard/home/format'
import { TRIALS_ENDING_DAYS } from '@/features/subscriptions/trial/trialList'
import { InvoiceFinalizeFailureReason } from '@/rpc/api/invoices/v1/models_pb'
import { HomeAttentionRowKey, RejectedEventReason } from '@/rpc/api/stats/v1/home_pb'

import type { HomeAttentionRow } from '@/edition/types'
import type { HomeAttentionResponse } from '@/rpc/api/stats/v1/home_pb'

export const ATTENTION_GROUPS: { id: HomeAttentionRow['group']; title: string }[] = [
  { id: 'money', title: 'Money' },
  { id: 'blocked', title: 'Blocked' },
  { id: 'approvals', title: 'Approvals' },
  { id: 'customers', title: 'Customers' },
]

// Core's rows and the permission each one's data needs: the server withholds the rest.
// `standard`: shown only to organizations with the pages Express leaves out.
const CORE_ROWS: { key: HomeAttentionRowKey; perm: string; standard?: true }[] = [
  { key: HomeAttentionRowKey.FAILED_PAYMENTS, perm: 'billing:invoices:read' },
  { key: HomeAttentionRowKey.OVERDUE, perm: 'billing:invoices:read' },
  { key: HomeAttentionRowKey.BLOCKED_DRAFTS, perm: 'billing:invoices:read' },
  { key: HomeAttentionRowKey.REJECTED_EVENTS, perm: 'events:read', standard: true },
  { key: HomeAttentionRowKey.FAILING_WEBHOOKS, perm: 'developers:read' },
  {
    key: HomeAttentionRowKey.QUOTES_AWAITING_SIGNATURE,
    perm: 'billing:quotes:read',
    standard: true,
  },
  { key: HomeAttentionRowKey.TRIALS_ENDING, perm: 'billing:subscriptions:read' },
  { key: HomeAttentionRowKey.CANCELLING, perm: 'billing:subscriptions:read' },
]

const shownRows = (standard: boolean) => CORE_ROWS.filter(row => standard || !row.standard)

export const readsCoreAttention = (has: (perm: string) => boolean, standard: boolean) =>
  shownRows(standard).some(row => has(row.perm))

export const coreAttentionWithheld = (data: HomeAttentionResponse, standard: boolean) => {
  const withheld = new Set(data.withheld)
  return shownRows(standard).every(row => withheld.has(row.key))
}

// What blocks most of them, as one short line.
const BLOCKED_REASON: Record<InvoiceFinalizeFailureReason, string> = {
  [InvoiceFinalizeFailureReason.USAGE]: 'Usage not ready',
  [InvoiceFinalizeFailureReason.TAX]: 'Missing tax setup',
  [InvoiceFinalizeFailureReason.CREDIT]: 'Credit not applied',
  [InvoiceFinalizeFailureReason.UNRATED]: 'Usage without a rate',
  [InvoiceFinalizeFailureReason.OTHER]: 'Needs a look',
}

const REJECTED_REASON: Record<RejectedEventReason, string> = {
  [RejectedEventReason.UNKNOWN_CUSTOMER]: 'Unknown customer',
  [RejectedEventReason.INVALID_TIMESTAMP]: 'Invalid timestamp',
  [RejectedEventReason.INVALID_EVENT]: 'Invalid event',
  [RejectedEventReason.OTHER]: 'Other',
}

/** "api.acme.io/hooks", or the URL as given when it does not parse. */
const hostAndPath = (url: string) => {
  try {
    const parsed = new URL(url)
    return `${parsed.host}${parsed.pathname.replace(/\/$/, '')}`
  } catch {
    return url
  }
}

const join = (parts: (string | false | undefined)[]) => parts.filter(Boolean).join(' · ')

/**
 * Core's Needs attention rows, those with a count only. `standard`: the organization has the
 * pages Express leaves out (quotes, events).
 */
export const coreAttentionRows = (
  data: HomeAttentionResponse,
  { standard, now = new Date() }: { standard: boolean; now?: Date }
): HomeAttentionRow[] => {
  const money = moneyFormatter(data.currency)
  const rows: HomeAttentionRow[] = []

  // Money: its amount on the right, red dots. The rest: a count, neutral.
  const overdue = data.overdue
  if (overdue && overdue.invoices > 0n) {
    const late = overdue.buckets
      .filter(bucket => bucket.minDays > 60)
      .reduce((sum, bucket) => sum + bucket.invoices, 0n)
    rows.push({
      id: 'overdue',
      group: 'money',
      tone: 'critical',
      label: 'Overdue',
      count: Number(overdue.invoices),
      value: money(overdue.amount),
      detail: join([
        `${formatCount(overdue.invoices)} ${plural(overdue.invoices, 'invoice', 'invoices')}`,
        late > 0n && `${formatCount(late)} over 60 days`,
      ]),
      href: 'invoices?overdue=1',
    })
  }
  const failed = data.failedPayments
  if (failed && failed.invoices > 0n) {
    rows.push({
      id: 'failed-payments',
      group: 'money',
      tone: 'critical',
      label: 'Failed payments',
      count: Number(failed.invoices),
      value: money(failed.amount),
      detail: join([
        `${formatCount(failed.invoices)} ${plural(failed.invoices, 'invoice', 'invoices')}`,
        failed.nextRetryAt && `next retry ${relativeDay(timestampDate(failed.nextRetryAt), now)}`,
      ]),
      href: 'invoices?in_recovery=1',
    })
  }
  const blocked = data.blockedDrafts
  if (blocked && blocked.invoices > 0n) {
    const top = [...blocked.reasons]
      .filter(reason => reason.invoices > 0n)
      .sort((a, b) => Number(b.invoices - a.invoices))[0]
    rows.push({
      id: 'blocked-drafts',
      group: 'blocked',
      tone: 'warning',
      label: 'Drafts blocked',
      count: Number(blocked.invoices),
      detail: top ? BLOCKED_REASON[top.reason] : undefined,
      href: 'invoices?blocked=1',
    })
  }
  const rejected = data.rejectedEvents
  if (standard && rejected && rejected.events > 0n) {
    rows.push({
      id: 'rejected-events',
      group: 'blocked',
      tone: 'warning',
      label: 'Usage events rejected',
      count: Number(rejected.events),
      detail: join([
        'Last 24 h',
        rejected.topReason !== undefined && REJECTED_REASON[rejected.topReason].toLowerCase(),
      ]),
      href: 'developers/events',
    })
  }
  const webhooks = data.failingWebhooks
  if (webhooks && webhooks.endpoints > 0n) {
    const single = webhooks.endpoints === 1n && webhooks.endpointId
    rows.push({
      id: 'failing-webhooks',
      group: 'blocked',
      tone: 'warning',
      label: plural(webhooks.endpoints, 'Webhook failing', 'Webhooks failing'),
      count: Number(webhooks.endpoints),
      detail: webhooks.failingSince
        ? `Since ${timeOrDay(timestampDate(webhooks.failingSince))}`
        : webhooks.endpointUrl && hostAndPath(webhooks.endpointUrl),
      href: single ? `developers/webhooks/endpoints/${webhooks.endpointId}` : 'developers/webhooks',
    })
  }
  const quotes = data.quotesAwaitingSignature
  if (standard && quotes && quotes.quotes > 0n) {
    const sent = quotes.oldestSentAt && timestampDate(quotes.oldestSentAt)
    const days = sent ? differenceInCalendarDays(now, sent) : undefined
    rows.push({
      id: 'quotes-awaiting-signature',
      group: 'approvals',
      tone: 'info',
      label: 'Quotes awaiting signature',
      count: Number(quotes.quotes),
      detail: join([
        `${money(quotes.arr)} ARR`,
        days !== undefined && days > 0 && `oldest ${days} ${plural(days, 'day', 'days')}`,
      ]),
      href: 'quotes?status=PENDING',
    })
  }
  // Only those without a card: the ones converting are in Next 30 days.
  const trials = data.trialsEnding
  if (trials && trials.withoutPaymentMethod > 0n) {
    const days = trials.withinDays
    rows.push({
      id: 'trials-without-card',
      group: 'customers',
      tone: 'warning',
      label: 'Trials without card',
      count: Number(trials.withoutPaymentMethod),
      detail: `Ending ${days === 7 ? 'this week' : `in ${days} days`} · ${formatCount(trials.withoutPaymentMethod)} of ${formatCount(trials.subscriptions)}`,
      href:
        days === TRIALS_ENDING_DAYS
          ? 'subscriptions?trial=ending'
          : `subscriptions?trial=ending&trial_days=${days}`,
    })
  }
  const cancelling = data.cancelling
  if (cancelling && cancelling.subscriptions > 0n) {
    rows.push({
      id: 'cancelling',
      group: 'customers',
      tone: 'warning',
      label: 'Cancelling at period end',
      count: Number(cancelling.subscriptions),
      detail: `${money(cancelling.mrr)} MRR`,
      href: 'subscriptions?cancelling=1',
    })
  }
  return rows
}
