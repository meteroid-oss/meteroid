import { timestampDate } from '@bufbuild/protobuf/wkt'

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
import type {
  HomeAttentionResponse,
  HomeAttentionResponse_AgeBucket,
} from '@/rpc/api/stats/v1/home_pb'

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

const BLOCKED_REASON: Record<InvoiceFinalizeFailureReason, string> = {
  [InvoiceFinalizeFailureReason.USAGE]: 'usage',
  [InvoiceFinalizeFailureReason.TAX]: 'tax',
  [InvoiceFinalizeFailureReason.CREDIT]: 'credit',
  [InvoiceFinalizeFailureReason.OTHER]: 'other',
}

const REJECTED_REASON: Record<RejectedEventReason, string> = {
  [RejectedEventReason.UNKNOWN_CUSTOMER]: 'Unknown customer',
  [RejectedEventReason.INVALID_TIMESTAMP]: 'Invalid timestamp',
  [RejectedEventReason.INVALID_EVENT]: 'Invalid event',
  [RejectedEventReason.OTHER]: 'Other',
}

const ageLabel = (bucket: HomeAttentionResponse_AgeBucket) =>
  bucket.maxDays === undefined
    ? `${Math.max(bucket.minDays - 1, 0)}+ d`
    : `${bucket.minDays}–${bucket.maxDays} d`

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

  const failed = data.failedPayments
  if (failed && failed.invoices > 0n) {
    rows.push({
      id: 'failed-payments',
      group: 'money',
      tone: 'critical',
      label: plural(failed.invoices, 'Failed payment', 'Failed payments'),
      count: Number(failed.invoices),
      detail: join([
        `${money(failed.amount)} in recovery`,
        failed.nextRetryAt && `next retry ${relativeDay(timestampDate(failed.nextRetryAt), now)}`,
      ]),
      href: 'invoices?in_recovery=1',
    })
  }

  const overdue = data.overdue
  if (overdue && overdue.invoices > 0n) {
    rows.push({
      id: 'overdue',
      group: 'money',
      tone: 'critical',
      label: 'Overdue',
      count: Number(overdue.invoices),
      detail: join(
        overdue.buckets
          .filter(bucket => bucket.invoices > 0n)
          .map(bucket => `${money(bucket.amount)} · ${ageLabel(bucket)}`)
      ),
      href: 'invoices?overdue=1',
    })
  }

  const blocked = data.blockedDrafts
  if (blocked && blocked.invoices > 0n) {
    rows.push({
      id: 'blocked-drafts',
      group: 'blocked',
      tone: 'warning',
      label: plural(blocked.invoices, 'Draft that can’t be issued', 'Drafts that can’t be issued'),
      count: Number(blocked.invoices),
      detail: join(
        blocked.reasons
          .filter(reason => reason.invoices > 0n)
          .map(reason => `${formatCount(reason.invoices)} ${BLOCKED_REASON[reason.reason]}`)
      ),
      href: 'invoices?blocked=1',
    })
  }

  const rejected = data.rejectedEvents
  if (standard && rejected && rejected.events > 0n) {
    rows.push({
      id: 'rejected-events',
      group: 'blocked',
      tone: 'warning',
      label: plural(rejected.events, 'Usage event rejected', 'Usage events rejected'),
      count: Number(rejected.events),
      detail: join([
        'in 24 h',
        rejected.topReason !== undefined && REJECTED_REASON[rejected.topReason],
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
      tone: 'critical',
      label: plural(webhooks.endpoints, 'Webhook endpoint failing', 'Webhook endpoints failing'),
      count: Number(webhooks.endpoints),
      detail: join([
        webhooks.endpointUrl && hostAndPath(webhooks.endpointUrl),
        webhooks.failingSince && `since ${timeOrDay(timestampDate(webhooks.failingSince))}`,
      ]),
      href: single ? `developers/webhooks/endpoints/${webhooks.endpointId}` : 'developers/webhooks',
    })
  }

  const quotes = data.quotesAwaitingSignature
  if (standard && quotes && quotes.quotes > 0n) {
    const sent = quotes.oldestSentAt && timestampDate(quotes.oldestSentAt)
    const ago = sent && relativeDay(sent, now)
    rows.push({
      id: 'quotes-awaiting-signature',
      group: 'approvals',
      tone: 'info',
      label: plural(quotes.quotes, 'Quote awaiting signature', 'Quotes awaiting signature'),
      count: Number(quotes.quotes),
      detail: join([
        `${money(quotes.arr)} ARR`,
        ago && (quotes.quotes === 1n ? `sent ${ago}` : `oldest sent ${ago}`),
      ]),
      href: 'quotes?status=PENDING',
    })
  }

  const trials = data.trialsEnding
  if (trials && trials.subscriptions > 0n) {
    const days = trials.withinDays
    rows.push({
      id: 'trials-ending',
      group: 'customers',
      tone: 'warning',
      label: `${plural(trials.subscriptions, 'Trial', 'Trials')} ending ${days === 7 ? 'this week' : `in ${days} days`}`,
      count: Number(trials.subscriptions),
      detail:
        trials.withoutPaymentMethod > 0n
          ? `${formatCount(trials.withoutPaymentMethod)} without a payment method`
          : undefined,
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
      tone: 'critical',
      label: 'Cancelling at period end',
      count: Number(cancelling.subscriptions),
      detail: `${money(cancelling.mrr)} MRR`,
      href: 'subscriptions?cancelling=1',
    })
  }

  return rows
}
