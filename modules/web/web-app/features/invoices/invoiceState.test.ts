import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { InvoicePaymentStatus, InvoiceSchema, InvoiceStatus } from '@/rpc/api/invoices/v1/models_pb'

import { failedLabel, invoiceRowState, openLabel, overdueLabel } from './invoiceState'

const year = '(, 2026)?'

describe('invoiceRowState', () => {
  const invoice = (paymentStatus: InvoicePaymentStatus, dueAt?: string, daysPastDue = 0) =>
    create(InvoiceSchema, {
      status: InvoiceStatus.FINALIZED,
      paymentStatus,
      amountDue: 50000n,
      currency: 'USD',
      dueAt,
      daysPastDue,
    })

  it('reads an unpaid invoice past due as Overdue with the days the server counts (Kestrel, 10 days)', () => {
    expect(
      invoiceRowState(invoice(InvoicePaymentStatus.UNPAID, '2026-09-29T00:00:00', 10))
    ).toEqual({
      kind: 'overdue',
      days: 10,
    })
  })

  it("reads an invoice due on the customer's today as Open, and Overdue · 1 day the next day", () => {
    expect(invoiceRowState(invoice(InvoicePaymentStatus.UNPAID, '2026-10-09T00:00:00')).kind).toBe(
      'open'
    )
    expect(invoiceRowState(invoice(InvoicePaymentStatus.UNPAID, '2026-10-08T00:00:00', 1))).toEqual(
      { kind: 'overdue', days: 1 }
    )
  })

  it('reads a net-30 invoice not yet due as Open (Meridian)', () => {
    const state = invoiceRowState(invoice(InvoicePaymentStatus.UNPAID, '2026-10-31T00:00:00'))
    expect(state.kind).toBe('open')
    expect(state.kind === 'open' && state.due).toMatch(new RegExp(`^Oct 31${year}$`))
  })

  it('reads a failed charge as failed, before or after its due date', () => {
    const before = invoiceRowState(invoice(InvoicePaymentStatus.ERRORED, '2026-10-31T00:00:00'))
    expect(before.kind).toBe('failed')
    expect(before.kind === 'failed' && before.due).toMatch(new RegExp(`^Oct 31${year}$`))
    const after = invoiceRowState(invoice(InvoicePaymentStatus.ERRORED, '2026-09-29T00:00:00', 10))
    expect(after.kind === 'failed' && (after.days ?? 0) > 0).toBe(true)
    expect(invoiceRowState(invoice(InvoicePaymentStatus.ERRORED))).toEqual({
      kind: 'failed',
    })
  })

  it('leaves paid and in-flight invoices to their own badge', () => {
    expect(
      invoiceRowState(invoice(InvoicePaymentStatus.PAID, '2026-09-01T00:00:00', 38)).kind
    ).toBe('settled')
    expect(
      invoiceRowState(invoice(InvoicePaymentStatus.PROCESSING, '2026-09-01T00:00:00', 38)).kind
    ).toBe('settled')
  })
})

describe('overdueLabel', () => {
  it('counts the days late, singular for one', () => {
    expect(overdueLabel(1)).toBe('Overdue · 1 day')
    expect(overdueLabel(12)).toBe('Overdue · 12 days')
  })
})

describe('openLabel', () => {
  it('names the due date when there is one', () => {
    expect(openLabel('Oct 31')).toBe('Open · due Oct 31')
    expect(openLabel()).toBe('Open')
  })
})

describe('failedLabel', () => {
  it('names the due date when there is one', () => {
    expect(failedLabel('Oct 31')).toBe('Payment failed · due Oct 31')
    expect(failedLabel()).toBe('Payment failed')
  })

  it('counts the days once past its due date', () => {
    expect(failedLabel('Sep 29', 3)).toBe('Payment failed · 3 days overdue')
    expect(failedLabel('Sep 29', 1)).toBe('Payment failed · 1 day overdue')
  })
})
