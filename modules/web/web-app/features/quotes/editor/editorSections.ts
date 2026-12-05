import { createQuoteSchema } from '@/features/quotes/editor/quoteFormSchema'
import { PAYMENT_SWITCH_LABELS } from '@/features/quotes/editor/quoteLabels'

import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'

/**
 * The editor's three steps: the deal (the subscription it sells, its terms and billing, as a new
 * subscription's page), the document the customer reads and signs, then sending it. The form keeps
 * every field across the steps; any step can be opened at any time.
 */
export const QUOTE_STEPS = [
  { id: 1, label: 'Deal', next: 'Next: Document' },
  { id: 2, label: 'Document', next: 'Next: Signing' },
  { id: 3, label: 'Signing', next: undefined },
] as const

export type QuoteStep = (typeof QUOTE_STEPS)[number]['id']

export const QUOTE_SECTIONS = [
  { id: 'quote-details', label: 'Quote details', step: 1 },
  { id: 'quote-lines', label: 'Pricing', step: 1 },
  { id: 'quote-coupons', label: 'Coupons', step: 1 },
  { id: 'quote-terms', label: 'Terms', step: 1 },
  { id: 'quote-payment', label: 'Billing configuration', step: 1 },
  { id: 'quote-document', label: 'Document', step: 2 },
  { id: 'quote-signers', label: 'Who signs', step: 3 },
  { id: 'quote-internal', label: 'Internal', step: 3 },
  { id: 'quote-summary', label: 'Summary', step: 3 },
] as const

export type QuoteSectionId = (typeof QUOTE_SECTIONS)[number]['id']

export interface QuoteSectionLink {
  id: QuoteSectionId
  label: string
  step: QuoteStep
}

export const stepOfSection = (id: QuoteSectionId): QuoteStep =>
  QUOTE_SECTIONS.find(section => section.id === id)?.step ?? 1

/** What a template leaves out: everything specific to one deal. */
export const DEAL_FIELDS: (keyof QuoteFormValues)[] = [
  'customer_id',
  'recipients',
  'expires_at',
  'valid_until',
  'start_date',
  'billing_start_date',
  'end_date',
  'quote_number',
  'internal_notes',
  'customProperties',
]

export const TEMPLATE_SECTIONS: QuoteSectionLink[] = [
  { id: 'quote-details', label: 'Plan', step: 1 },
  { id: 'quote-lines', label: 'Pricing', step: 1 },
  { id: 'quote-coupons', label: 'Coupons', step: 1 },
  { id: 'quote-payment', label: 'Billing configuration', step: 1 },
  { id: 'quote-document', label: 'Document', step: 2 },
  { id: 'quote-signers', label: 'Signing', step: 3 },
]

export interface SectionIssue {
  section: QuoteSectionId
  message: string
}

const FIELDS: Record<keyof QuoteFormValues, { section: QuoteSectionId; label: string }> = {
  customer_id: { section: 'quote-details', label: 'Customer' },
  quote_number: { section: 'quote-details', label: 'Quote number' },
  expires_at: { section: 'quote-details', label: 'Expiry date' },
  valid_until: { section: 'quote-details', label: 'Valid until' },
  plan_version_id: { section: 'quote-details', label: 'Plan' },
  start_date: { section: 'quote-lines', label: 'Start date' },
  billing_start_date: { section: 'quote-lines', label: 'Billing start date' },
  end_date: { section: 'quote-lines', label: 'End date' },
  trial_duration: { section: 'quote-lines', label: 'Trial' },
  trial_plan_id: { section: 'quote-lines', label: 'Trial' },
  trial_end_action: { section: 'quote-lines', label: 'Trial' },
  offer: { section: 'quote-lines', label: 'Offer' },
  offer_id: { section: 'quote-lines', label: 'Offer' },
  billing_day_anchor: { section: 'quote-payment', label: 'Billing day' },
  activation_condition: { section: 'quote-lines', label: 'Becomes active' },
  create_subscription_on_acceptance: { section: 'quote-signers', label: 'Subscription creation' },
  net_terms: { section: 'quote-payment', label: 'Net terms' },
  payment_methods_type: { section: 'quote-payment', label: 'Payment methods' },
  card_enabled: { section: 'quote-payment', label: 'Card' },
  direct_debit_enabled: { section: 'quote-payment', label: 'Direct debit' },
  bank_account_id: { section: 'quote-payment', label: 'Bank account' },
  auto_advance_invoices: {
    section: 'quote-payment',
    label: PAYMENT_SWITCH_LABELS.auto_advance_invoices,
  },
  charge_automatically: {
    section: 'quote-payment',
    label: PAYMENT_SWITCH_LABELS.charge_automatically,
  },
  invoice_memo: { section: 'quote-payment', label: 'Invoice memo' },
  internal_notes: { section: 'quote-internal', label: 'Internal notes' },
  customProperties: { section: 'quote-internal', label: 'Custom properties' },
  recipients: { section: 'quote-signers', label: 'Recipients' },
}

// Their schema rules carry messages written for people; the others get the field's name.
const OWN_MESSAGES = new Set<string>(['customer_id', 'plan_version_id', 'recipients', 'offer_id'])

/** What the form's own validation refuses, by section, in the words shown on submit. */
export function formIssues(
  values: Partial<QuoteFormValues>,
  ignored: (keyof QuoteFormValues)[] = []
): SectionIssue[] {
  const parsed = createQuoteSchema.safeParse(values)
  if (parsed.success) return []

  const seen = new Set<string>()
  return parsed.error.issues.flatMap(issue => {
    const field = String(issue.path[0] ?? '') as keyof QuoteFormValues
    const meta = FIELDS[field]
    if (!meta || ignored.includes(field)) return []
    const message = OWN_MESSAGES.has(field)
      ? issue.message
      : issue.code === 'invalid_type'
        ? `${meta.label} is not a valid value`
        : `${meta.label}: ${issue.message}`
    if (seen.has(message)) return []
    seen.add(message)
    return [{ section: meta.section, message }]
  })
}
