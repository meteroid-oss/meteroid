import { create, type MessageInitShape } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { InvoicePaymentStatus, InvoiceStatus } from '@/rpc/api/invoices/v1/models_pb'
import { FeeType } from '@/rpc/api/prices/v1/models_pb'
import { SubscriptionFeeBillingPeriod } from '@/rpc/api/subscriptions/v1/models_pb'
import {
  ComponentFeeSchema,
  PriceChangeLineSchema,
  ProrationSummarySchema,
  type ComponentFee,
} from '@/rpc/portal/subscription/v1/subscription_pb'

import {
  feeLabel,
  invoiceBadge,
  money,
  moneyStr,
  nextPayment,
  planChangeDue,
  priceChangeText,
  priceChangeTitle,
  rateStr,
  unitMinor,
} from './format'

describe('money', () => {
  it('formats a 2-decimal currency (USD) from cents, unchanged from prior behaviour', () => {
    expect(money(12345, 'USD')).toBe('$123.45')
    expect(money(29000, 'USD')).toBe('$290.00')
  })

  it('formats a 0-decimal currency (JPY) at its own precision, not /100', () => {
    expect(money(12345, 'JPY')).toBe('¥12,345')
  })

  it('formats a 3-decimal currency (KWD) at its own precision', () => {
    expect(money(12345, 'KWD')).toBe('KWD\u00A012.345')
  })

  it('compact trims trailing zeros only for a whole amount', () => {
    expect(money(29000, 'USD', { compact: true })).toBe('$290')
    expect(money(12345, 'USD', { compact: true })).toBe('$123.45')
  })
})

describe('moneyStr', () => {
  it('formats a decimal-string amount for a 2-decimal currency', () => {
    expect(moneyStr('40', 'USD')).toBe('$40.00')
    expect(moneyStr('40.5', 'USD')).toBe('$40.50')
  })

  it('formats a decimal-string amount for JPY (0 decimals) without scaling by 100', () => {
    expect(moneyStr('15000', 'JPY')).toBe('¥15,000')
  })

  it('formats a decimal-string amount for KWD (3 decimals)', () => {
    expect(moneyStr('12.345', 'KWD')).toBe('KWD\u00A012.345')
  })

  it('returns the raw string when it is not a number', () => {
    expect(moneyStr('not-a-number', 'USD')).toBe('not-a-number')
  })

  it('rounds half away from zero without float error', () => {
    expect(moneyStr('1.005', 'USD')).toBe('$1.01')
  })
})

describe('rateStr', () => {
  it('keeps sub-cent precision exact instead of rounding to 2 decimals', () => {
    expect(rateStr('0.001', 'USD')).toBe('$0.001')
    expect(rateStr('0.0005', 'USD')).toBe('$0.0005')
  })

  it('pads a whole rate to the usual 2 decimals', () => {
    expect(rateStr('290', 'USD')).toBe('$290.00')
  })

  it("pads to the currency's own decimals", () => {
    expect(rateStr('290', 'JPY')).toBe('¥290')
    expect(rateStr('0.5', 'JPY')).toBe('¥0.5')
    expect(rateStr('1.5', 'KWD')).toBe('KWD 1.500')
  })
})

describe('feeLabel credit pack', () => {
  const creditFee = (): ComponentFee =>
    create(ComponentFeeSchema, {
      feeType: FeeType.CREDIT,
      amount: '40',
      cadence: SubscriptionFeeBillingPeriod.MONTHLY,
      creditAmount: '5000',
      creditUnit: { creditUnitId: 'cu_1', code: 'HALYARD_CREDITS', precision: 0 },
      creditUnitLabel: {
        code: 'HALYARD_CREDITS',
        name: 'Halyard credit',
        pluralName: 'Halyard credits',
        precision: 0,
      },
    })

  it('names the credit amount by the unit, never its code', () => {
    expect(feeLabel(creditFee(), 'USD')).toBe('5,000 Halyard credits for $40.00 /mo')
  })

  it('says "credits" when the unit label is missing, still never the code', () => {
    const fee = creditFee()
    fee.creditUnitLabel = undefined
    expect(feeLabel(fee, 'USD')).toBe('5,000 credits for $40.00 /mo')
  })

  it('falls back to the money price alone when the pack has no credit amount', () => {
    const fee = create(ComponentFeeSchema, {
      feeType: FeeType.CREDIT,
      amount: '40',
      cadence: SubscriptionFeeBillingPeriod.MONTHLY,
    })
    expect(feeLabel(fee, 'USD')).toBe('$40.00 /mo')
  })

  it('returns an em dash when there is no fee', () => {
    expect(feeLabel(undefined, 'USD')).toBe('—')
  })
})

describe('feeLabel usage priced in a credit unit', () => {
  it('names the unit in the rate note', () => {
    const fee = create(ComponentFeeSchema, {
      feeType: FeeType.USAGE,
      amount: '',
      cadence: SubscriptionFeeBillingPeriod.MONTHLY,
      creditUnit: { creditUnitId: 'cu_1', code: 'HALYARD_CREDITS', precision: 0, rate: '0.01' },
      creditUnitLabel: {
        code: 'HALYARD_CREDITS',
        name: 'Halyard credit',
        pluralName: 'Halyard credits',
        precision: 0,
      },
    })
    expect(feeLabel(fee, 'USD')).toBe('Usage-based, in Halyard credits (1 Halyard credit = $0.01)')
  })
})

describe('nextPayment', () => {
  const invoice = {
    chargeAutomatically: true,
    chargeDate: '2026-11-19',
    dueDate: '2026-11-19',
    invoiceDate: '2026-11-18',
  }

  it('is the charge date when the invoice is charged to a payment method', () => {
    expect(nextPayment({ ...invoice, paymentMethod: 'pm_1' })).toEqual({
      charged: true,
      date: '2026-11-19',
      paymentMethod: 'pm_1',
    })
  })

  it('is the due date, never the invoice date, when nothing is charged automatically', () => {
    expect(nextPayment(invoice)).toEqual({ charged: false, date: '2026-11-19' })
    expect(nextPayment({ ...invoice, chargeAutomatically: false, paymentMethod: 'pm_1' })).toEqual({
      charged: false,
      date: '2026-11-19',
    })
    expect(nextPayment({ ...invoice, dueDate: undefined }).date).toBe('2026-11-18')
  })
})

describe('unitMinor', () => {
  const fee = (amount: string) =>
    create(ComponentFeeSchema, {
      feeType: FeeType.SLOT,
      amount,
      cadence: SubscriptionFeeBillingPeriod.MONTHLY,
    })

  it("reads a seat price in minor units at the currency's precision", () => {
    expect(unitMinor(fee('500'), 'JPY')).toBe(500)
    expect(unitMinor(fee('1.234'), 'KWD')).toBe(1234)
    expect(unitMinor(fee('12.5'), 'EUR')).toBe(1250)
  })

  it('has no unit for a free, missing or unreadable price', () => {
    expect(unitMinor(fee('0'), 'EUR')).toBeNull()
    expect(unitMinor(fee(''), 'EUR')).toBeNull()
    expect(unitMinor(undefined, 'EUR')).toBeNull()
  })

  it('prices a seat change in the currency, not in hundredths', () => {
    expect(money(unitMinor(fee('500'), 'JPY')! * 2, 'JPY')).toBe('¥1,000')
  })
})

describe('priceChangeText', () => {
  const line = (init: MessageInitShape<typeof PriceChangeLineSchema>) =>
    create(PriceChangeLineSchema, init)

  it('says a fee’s current and new price in the subscription currency', () => {
    expect(priceChangeText(line({ name: 'Platform', current: '99', new: '119' }), 'USD')).toBe(
      'Platform $99.00 → $119.00'
    )
  })

  it('keeps a usage rate’s digits, per unit', () => {
    expect(
      priceChangeText(
        line({ name: 'API calls', current: '0.002', new: '0.0025', usage: true }),
        'USD'
      )
    ).toBe('API calls $0.002 → $0.0025 (per unit)')
  })

  it('says when a fee is added or no longer included', () => {
    expect(priceChangeText(line({ name: 'SSO', new: '20' }), 'EUR')).toBe('SSO: added, €20.00')
    expect(priceChangeText(line({ name: 'Legacy support', current: '10' }), 'EUR')).toBe(
      'Legacy support: no longer included'
    )
  })

  it('names the plan the change moves to', () => {
    expect(priceChangeTitle({ scheduledDate: '2027-02-01' })).toBe(
      'From Feb 1, 2027, your prices change'
    )
    expect(priceChangeTitle({ scheduledDate: '2027-02-01', newPlanName: 'Growth' })).toBe(
      'From Feb 1, 2027, your prices change: your plan becomes Growth'
    )
  })
})

describe('planChangeDue', () => {
  // A 15.00 plan and a 3.00 add-on credited back, the add-on's paid 3.00 paying part of 50.00.
  const proration = (dueNow?: MessageInitShape<typeof ProrationSummarySchema>['dueNow']) =>
    create(ProrationSummarySchema, {
      chargesTotalCents: 5000n,
      creditsTotalCents: -1800n,
      dueNow,
    })

  it('is due what the checkout charges, not the prorated charges', () => {
    const due = planChangeDue(
      proration({
        subtotalCents: 5000n,
        totalCents: 5000n,
        appliedCreditsCents: 300n,
        amountDueCents: 4700n,
      })
    )
    expect(due).toEqual({
      charges: 5000,
      discount: 0,
      tax: 0,
      appliedCredits: 300,
      dueToday: 4700,
      credit: 1800,
    })
  })

  it('counts the tax and the discounts the invoice takes', () => {
    const due = planChangeDue(
      proration({
        subtotalCents: 5000n,
        discountCents: 500n,
        promotionalCreditsCents: 100n,
        taxCents: 880n,
        totalCents: 5280n,
        amountDueCents: 5280n,
      })
    )
    expect([due.discount, due.tax, due.dueToday]).toEqual([600, 880, 5280])
  })

  it('falls back to the prorated charges without a quote', () => {
    expect(planChangeDue(proration()).dueToday).toBe(5000)
    expect(planChangeDue(undefined).dueToday).toBe(0)
  })
})

describe('invoiceBadge', () => {
  it('reads a failed charge as Payment failed', () => {
    expect(
      invoiceBadge({
        status: InvoiceStatus.FINALIZED,
        paymentStatus: InvoicePaymentStatus.ERRORED,
      })
    ).toEqual({ label: 'Payment failed', tone: 'danger' })
  })
})
