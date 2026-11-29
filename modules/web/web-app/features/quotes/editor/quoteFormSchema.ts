import { z } from 'zod'

const recipientSchema = z.object({
  name: z.string().min(1, 'Recipient name is required'),
  email: z.string().email('Valid email is required'),
})

export const QUOTE_OFFER_MODES = ['none', 'plan', 'catalog'] as const

export const createQuoteSchema = z
  .object({
    /** Empty: the server numbers the quote. */
    quote_number: z.string().optional(),
    customer_id: z.string().min(1, 'Customer is required'),
    plan_version_id: z.string().min(1, 'Plan is required'),
    /** The subscription's start, its billing's too; unset: the day the quote is accepted. */
    start_date: z.date().optional(),
    /** Read from drafts saved before it was one date with `start_date`. */
    billing_start_date: z.date().optional(),
    end_date: z.date().optional(),
    trial_duration: z.number().min(0).optional(),
    /** With `trial_duration`: the plan whose features it gives. */
    trial_plan_id: z.string().optional(),
    /** With `trial_duration`; unset converts. */
    trial_end_action: z.enum(['convert', 'manual']).optional(),
    /** The offer it gives: none, its plan's start offer (a new quote's default), or a catalog one. */
    offer: z.enum(QUOTE_OFFER_MODES).default('plan'),
    /** With `offer` catalog. */
    offer_id: z.string().optional(),
    billing_day_anchor: z.preprocess(val => {
      if (val === '') return undefined
      return val
    }, z.number().min(1).max(31).optional()),
    expires_at: z.date().optional(),
    /** Read from drafts saved before `expires_at`. */
    valid_until: z.date().optional(),
    internal_notes: z.string().optional(),
    // Unset lets the server default it: due on receipt when the quote sells credit, else the plan's.
    net_terms: z.preprocess(
      val => (val === '' || val === null ? undefined : val),
      z.number().int('Enter a whole number of days').min(0).optional()
    ),
    recipients: z.array(recipientSchema).min(1, 'At least one recipient is required'),
    activation_condition: z.enum(['ON_START', 'ON_CHECKOUT', 'MANUAL']).default('ON_START'),
    payment_methods_type: z.enum(['online', 'bankTransfer', 'external']).default('online'),
    auto_advance_invoices: z.boolean().default(true),
    charge_automatically: z.boolean().default(true),
    invoice_memo: z.string().optional(),
    create_subscription_on_acceptance: z.boolean().default(true),
    customProperties: z.record(z.string(), z.unknown()).optional(),
  })
  .superRefine((value, ctx) => {
    if (value.offer === 'catalog' && !value.offer_id) {
      ctx.addIssue({ code: 'custom', message: 'Pick an offer', path: ['offer_id'] })
    }
  })

export type QuoteFormValues = z.infer<typeof createQuoteSchema>
