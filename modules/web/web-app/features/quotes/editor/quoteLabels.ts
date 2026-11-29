import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'

export const ACTIVATION_LABELS: Record<QuoteFormValues['activation_condition'], string> = {
  ON_START: 'On the start date',
  ON_CHECKOUT: 'Once the customer completes checkout',
  MANUAL: 'When you activate it',
}

export const PAYMENT_SWITCH_LABELS = {
  auto_advance_invoices: 'Finalize invoices automatically',
  charge_automatically: 'Collect payment automatically',
} as const

export const PAYMENT_LABELS: Record<QuoteFormValues['payment_methods_type'], string> = {
  online: 'Online',
  bankTransfer: 'Bank transfer',
  external: 'External',
}

/** The option picker's label: the cadence when the plan's options are its cadences. */
export const optionLabel = (byCadence: boolean) => (byCadence ? 'Billing cadence' : 'Option')

/** When the subscription starts, without a start date: the day the quote is accepted. */
export const startLabel = (start?: string) => start ?? 'When signed'
