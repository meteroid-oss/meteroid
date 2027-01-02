import { windowLabel } from '@/features/offers/grants'
import { creditExpiryLabel } from '@/features/productCatalog/coupons/discountLabel'
import { formatCurrencyNoRounding } from '@/utils/numbers'

import type { GrantKind, WindowForm } from '@/features/offers/grants'

type Json = Record<string, unknown>

export interface RevisionLine {
  name: string
  description?: string
  period: string
  price: string
  listPrice?: string
  discountPercent?: string
}

export interface RevisionGrant {
  kind: GrantKind
  /** What it gives: "20% off", "€25.00 credit", "SSO · enabled". */
  gives: string
  /** "30 days from start", "forever". */
  window: string
}

export interface RevisionOffer {
  name: string
  grants: RevisionGrant[]
}

export interface RevisionCoupon {
  code: string
  description?: string
  /** For a code giving an offer, the offer's name. */
  discount: string
  /** Undefined for a promotional credit, which has no duration, and for a code giving an offer. */
  duration?: string
  offer?: RevisionOffer
}

export interface RevisionSummary {
  quoteNumber?: string
  currency?: string
  customer?: string
  seller?: string
  startDate?: string
  endDate?: string
  /** The customer's day it expires on; absent from documents recorded before billing
   * timezones, whose `expiresAt` is a UTC day. */
  expiresOn?: string
  expiresAt?: string
  trialDays?: number
  trialFree?: boolean
  trialManual?: boolean
  netTerms?: number
  lines: RevisionLine[]
  coupons: RevisionCoupon[]
  offer?: RevisionOffer
  sections: { title: string; body: string }[]
  overview?: string
  terms?: string
  recipients: string[]
  countersigners: string[]
  consentText?: string
}

const str = (v: unknown) =>
  typeof v === 'string' ? v : typeof v === 'number' ? String(v) : undefined
const obj = (v: unknown): Json => (v && typeof v === 'object' ? (v as Json) : {})
const count = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : 0)

const PERIODS: Record<string, string> = {
  OneTime: 'One time',
  Monthly: 'Monthly',
  Quarterly: 'Quarterly',
  Semiannual: 'Semiannual',
  Annual: 'Yearly',
}

const formatFee = (fee: unknown, currency: string): string => {
  const [variant, raw] = Object.entries(obj(fee))[0] ?? []
  if (!variant) return '—'
  const value = obj(raw)
  const money = (v: unknown) => {
    const s = str(v)
    return s === undefined ? '—' : formatCurrencyNoRounding(s, currency)
  }
  const quantity = Number(value.quantity ?? 1)
  const times = quantity > 1 ? `${quantity} × ` : ''
  switch (variant) {
    case 'Rate':
      return money(value.rate)
    case 'OneTime':
    case 'Recurring':
      return `${times}${money(value.rate)}`
    case 'Credit':
      return `${times}${money(value.rate)} (${str(value.credit_amount) ?? '?'} credit)`
    case 'Capacity':
      return `${money(value.rate)}, ${str(value.included) ?? 0} included, then ${money(value.overage_rate)}/unit`
    case 'Slot':
      return `${money(value.unit_rate)} per ${str(value.unit) ?? 'slot'}`
    case 'Usage': {
      const [model, params] = Object.entries(obj(value.model))[0] ?? []
      const rate = str(obj(params).rate)
      return rate !== undefined
        ? `Usage (${model}): ${money(rate)}`
        : `Usage (${model ?? 'metered'})`
    }
    default:
      return variant
  }
}

/** An amount in major units of its currency, as a document records it. */
const documentMoney = (amount: unknown, currency: unknown) => {
  const a = str(amount)
  const c = str(currency)
  return a !== undefined && c !== undefined ? formatCurrencyNoRounding(a, c) : '—'
}

const formatCouponDiscount = (variant: string | undefined, raw: unknown): string => {
  const value = obj(raw)
  switch (variant) {
    case 'Percentage':
      return `${str(raw) ?? '—'}% off`
    case 'Fixed':
      return `${documentMoney(value.amount, value.currency)} off`
    case 'Credit': {
      const days = typeof value.expires_in_days === 'number' ? value.expires_in_days : undefined
      return [
        `${documentMoney(value.amount, value.currency)} credit`,
        days !== undefined && creditExpiryLabel(days).toLowerCase(),
        value.scope === 'SUBSCRIPTION' && 'subscription only',
      ]
        .filter(Boolean)
        .join(', ')
    }
    default:
      return 'Discount'
  }
}

const GRANT_KINDS: Record<string, GrantKind> = {
  discount: 'discount',
  credit: 'credit',
  entitlement: 'entitlement',
  add_on: 'addOn',
}

const parseWindow = (raw: unknown): WindowForm => {
  const window = obj(raw)
  const duration = obj(window.duration)
  const anchor = window.from === 'billing_start' ? 'billing' : 'start'
  switch (duration.type) {
    case 'days':
      return { anchor, duration: 'days', count: count(duration.days) }
    case 'months':
      return { anchor, duration: 'months', count: count(duration.months) }
    case 'invoices':
      return { anchor, duration: 'invoices', count: count(duration.invoices) }
    case 'until_billing_starts':
      return { anchor, duration: 'untilBilling' }
    default:
      return { anchor, duration: 'forever' }
  }
}

const grantValue = (raw: unknown): string => {
  const value = obj(raw)
  switch (value.type) {
    case 'disabled':
      return 'disabled'
    case 'unlimited':
      return 'unlimited'
    case 'number': {
      const n = Number(str(value.number))
      return Number.isFinite(n) ? n.toLocaleString('en-US') : (str(value.number) ?? '—')
    }
    case 'text':
      return str(value.text) ?? '—'
    default:
      return 'enabled'
  }
}

/** The web's wording of a grant (as `grantDefinitionLabel` words a live one), else the document's. */
const grantGives = (raw: unknown): string | undefined => {
  const gives = obj(raw)
  const addOns = (n: number) => (n === 0 ? undefined : n === 1 ? '1 add-on' : `${n} add-ons`)
  const scoped = (text: string, n: number) => {
    const scope = addOns(n)
    return scope ? `${text} · ${scope}` : text
  }
  switch (gives.type) {
    case 'percent_off': {
      const percent = Number(str(gives.percent))
      const shown = Number.isFinite(percent) ? String(percent) : (str(gives.percent) ?? '—')
      return scoped(`${shown}% off`, count(gives.add_ons))
    }
    case 'amount_off':
      return scoped(`${documentMoney(gives.amount, gives.currency)} off`, count(gives.add_ons))
    case 'credit': {
      const credit = `${documentMoney(gives.amount, gives.currency)} credit`
      return gives.subscription_only === true ? `${credit} · this subscription` : credit
    }
    case 'entitlement':
      return `${str(gives.feature) ?? 'Feature'} · ${grantValue(gives.value)}`
    case 'add_on': {
      const quantity = count(gives.quantity) > 1 ? ` × ${count(gives.quantity)}` : ''
      return `${str(gives.add_on) ?? 'Add-on'}${quantity} · free${gives.kept === true ? ', then paid' : ''}`
    }
    default:
      return undefined
  }
}

const parseOffer = (raw: unknown): RevisionOffer | undefined => {
  if (!raw || typeof raw !== 'object') return undefined
  const offer = obj(raw)
  const grants = Array.isArray(offer.grants) ? offer.grants.map(obj) : []
  return {
    name: str(offer.name) ?? 'Offer',
    grants: grants.map(grant => ({
      kind: GRANT_KINDS[str(grant.kind) ?? ''] ?? 'discount',
      gives: grantGives(grant.gives) ?? str(grant.label) ?? '—',
      window: windowLabel(parseWindow(grant.window)),
    })),
  }
}

const parseCoupon = (coupon: Json): RevisionCoupon => {
  const [variant, raw] = Object.entries(obj(coupon.discount))[0] ?? []
  const periods = typeof coupon.recurring_value === 'number' ? coupon.recurring_value : undefined
  const months = typeof coupon.duration_months === 'number' ? coupon.duration_months : undefined
  const offer = variant ? undefined : parseOffer(coupon.offer)
  return {
    code: str(coupon.code) ?? '',
    description: str(coupon.description),
    discount: offer ? offer.name : formatCouponDiscount(variant, raw),
    offer,
    duration:
      variant === 'Credit' || offer
        ? undefined
        : months !== undefined
          ? `For ${months} ${months === 1 ? 'month' : 'months'}`
          : periods === undefined
            ? 'Forever'
            : periods === 1
              ? 'Once'
              : `First ${periods} billing periods`,
  }
}

export const parseRevisionDocument = (document: string): RevisionSummary | undefined => {
  let doc: Json
  try {
    doc = obj(JSON.parse(document))
  } catch {
    return undefined
  }
  const currency = str(doc.currency) ?? 'USD'
  const list = (v: unknown) => (Array.isArray(v) ? v.map(obj) : [])

  return {
    quoteNumber: str(doc.quote_number),
    currency,
    customer: str(obj(doc.customer).name),
    seller: str(obj(doc.seller).name),
    startDate: str(doc.billing_start_date),
    endDate: str(doc.billing_end_date),
    expiresOn: str(doc.expires_on),
    expiresAt: str(doc.expires_at),
    trialDays: typeof doc.trial_duration_days === 'number' ? doc.trial_duration_days : undefined,
    trialFree: typeof doc.trial_free === 'boolean' ? doc.trial_free : undefined,
    trialManual: doc.trial_end_action === 'MANUAL',
    netTerms: typeof doc.net_terms === 'number' ? doc.net_terms : undefined,
    lines: list(doc.lines).map(line => {
      const quantity =
        typeof line.quantity === 'number' && line.quantity > 1 ? ` (x${line.quantity})` : ''
      return {
        name: `${str(line.name) ?? ''}${quantity}`,
        description: str(line.description),
        period: PERIODS[str(line.period) ?? ''] ?? str(line.period) ?? '',
        price: formatFee(line.fee, currency),
        listPrice: line.list_fee ? formatFee(line.list_fee, currency) : undefined,
        discountPercent: str(line.discount_percent),
      }
    }),
    coupons: list(doc.coupons).map(parseCoupon),
    offer: parseOffer(doc.offer),
    sections: list(doc.sections).map(s => ({ title: str(s.title) ?? '', body: str(s.body) ?? '' })),
    overview: str(doc.overview),
    terms: str(doc.terms_and_services),
    recipients: list(doc.recipients).map(r => `${str(r.name) ?? ''} <${str(r.email) ?? ''}>`),
    countersigners: list(doc.countersigners).map(
      c => `${str(c.name) ?? ''} <${str(c.email) ?? ''}>${c.automatic ? ' (automatic)' : ''}`
    ),
    consentText: str(doc.consent_text),
  }
}
