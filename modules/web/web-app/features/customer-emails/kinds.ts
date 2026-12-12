// The kinds of customer emails, as the screens name them.

import { createConnectQueryKey } from '@connectrpc/connect-query'

import { getEmailSettings } from '@/rpc/api/customeremails/v1/customeremails-CustomerEmailsService_connectquery'
import { EmailKind } from '@/rpc/api/customeremails/v1/models_pb'

export interface EmailKindMeta {
  kind: EmailKind
  label: string
  description: string
  editableCopy: boolean
  attachesDocument: boolean
  /** Sent on the schedule a module's page edits: listed only when one does. */
  scheduled?: boolean
  /** Sent by a module only: listed only when one declares it. */
  sentByModule?: boolean
}

// Static catalogue: labels and chip defaults when the server has not answered yet.
// `EmailKindInfo` from the server wins for the enabled/editable/attachment flags.
export const EMAIL_KIND_META: EmailKindMeta[] = [
  {
    kind: EmailKind.INVOICE_READY,
    label: 'Invoice ready',
    description: 'Sent when an invoice is finalized.',
    editableCopy: false,
    attachesDocument: true,
  },
  {
    kind: EmailKind.INVOICE_PAID,
    label: 'Receipt',
    description: 'Sent when an invoice is paid in full.',
    editableCopy: false,
    attachesDocument: true,
  },
  {
    kind: EmailKind.CREDIT_NOTE_ISSUED,
    label: 'Credit note issued',
    description: 'Sent when a credit note is finalized.',
    editableCopy: false,
    attachesDocument: true,
  },
  {
    kind: EmailKind.PAYMENT_FAILED,
    label: 'Payment failed',
    description: 'Sent when an automatic charge fails and the invoice needs attention.',
    editableCopy: false,
    attachesDocument: true,
  },
  {
    kind: EmailKind.AUTHENTICATION_REQUIRED,
    label: 'Authentication required',
    description: 'Sent when the bank asks the customer to confirm a charge (3-D Secure).',
    editableCopy: false,
    attachesDocument: false,
  },
  {
    kind: EmailKind.PAYMENT_REMINDER,
    label: 'Payment reminders',
    description: 'Scheduled before and after the due date for invoices awaiting payment.',
    editableCopy: true,
    attachesDocument: true,
    scheduled: true,
  },
  {
    kind: EmailKind.QUOTE_READY,
    label: 'Quote ready',
    description: 'Sent to the quote recipients when you click Send to customer.',
    editableCopy: false,
    attachesDocument: false,
  },
  {
    kind: EmailKind.QUOTE_ACCEPTED,
    label: 'Quote accepted',
    description: '',
    editableCopy: false,
    attachesDocument: false,
  },
  {
    kind: EmailKind.PAYMENT_METHOD_EXPIRING,
    label: 'Card expiring',
    description:
      'Sent before the card an automatically charged subscription uses expires, with a link to update it.',
    editableCopy: false,
    attachesDocument: false,
  },
  {
    kind: EmailKind.SUBSCRIPTION_CANCELLED,
    label: 'Cancellation confirmed',
    description: 'Sent when a subscription cancellation is recorded, with its end date.',
    editableCopy: false,
    attachesDocument: false,
  },
  {
    kind: EmailKind.RENEWAL_REMINDER,
    label: 'Renewal reminder',
    description:
      'Sent once before a subscription renews or ends, with its opt-out deadline. Its lead is set in Settings → Renewals.',
    editableCopy: false,
    attachesDocument: false,
    sentByModule: true,
  },
  {
    kind: EmailKind.TRIAL_STARTED,
    label: 'Trial started',
    description:
      'Sent when a trial starts with a payment method on file, with the amount charged once it ends.',
    editableCopy: false,
    attachesDocument: false,
  },
  {
    kind: EmailKind.TRIAL_ENDING,
    label: 'Trial ending',
    description: 'Sent 7 days before a trial ends, with what follows it.',
    editableCopy: false,
    attachesDocument: false,
  },
  {
    kind: EmailKind.TRIAL_ENDED,
    label: 'Trial ended',
    description: 'Sent when a trial ends without converting: cancelled, switched or awaiting payment.',
    editableCopy: false,
    attachesDocument: false,
  },
  {
    kind: EmailKind.PRICE_CHANGE_NOTICE,
    label: 'Price change notice',
    description:
      'Sent before a subscription moves to new prices, with its monthly amount today and on the new prices.',
    editableCopy: false,
    attachesDocument: false,
    sentByModule: true,
  },
  {
    kind: EmailKind.WALLET_BALANCE_LOW,
    label: 'Low balance',
    description: "Sent when a customer's prepaid balance falls below its alert threshold.",
    editableCopy: false,
    attachesDocument: false,
    sentByModule: true,
  },
  {
    kind: EmailKind.AUTO_TOP_UP_FAILED,
    label: 'Automatic top-up failed',
    description: 'Sent when an automatic top-up cannot be charged, and when top-ups are paused.',
    editableCopy: false,
    attachesDocument: false,
    sentByModule: true,
  },
  {
    kind: EmailKind.SPEND_LIMIT_THRESHOLD,
    label: 'Spend limit alert',
    description: "Sent when a customer's usage charges pass an alert threshold of a spend limit.",
    editableCopy: false,
    attachesDocument: false,
    sentByModule: true,
  },
  {
    kind: EmailKind.SPEND_LIMIT_REACHED,
    label: 'Spend limit reached',
    description: "Sent when a customer's usage charges reach a spend limit.",
    editableCopy: false,
    attachesDocument: false,
    sentByModule: true,
  },
  {
    kind: EmailKind.PAYMENT_METHOD_REQUESTED,
    label: 'Payment method request (migration)',
    description:
      'Sent to customers moved from another billing system, to add a payment method before their next renewal.',
    editableCopy: false,
    attachesDocument: false,
    sentByModule: true,
  },
]

export const emailKindMeta = (kind: EmailKind) => EMAIL_KIND_META.find(m => m.kind === kind)

export const emailKindLabel = (kind: EmailKind): string => emailKindMeta(kind)?.label ?? 'Email'

export const emailSettingsQueryKey = (invoicingEntityId: string) =>
  createConnectQueryKey({
    schema: getEmailSettings,
    input: { invoicingEntityId },
    cardinality: 'finite',
  })

