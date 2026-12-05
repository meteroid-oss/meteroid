import { describe, expect, it } from 'vitest'

import { InvoicePaymentStatus } from '@/rpc/api/invoices/v1/models_pb'

import { eventReachedInvoice } from './testGateway'

const state = (paymentStatus: InvoicePaymentStatus, transactions = 1) => ({
  paymentStatus,
  transactions: Array.from({ length: transactions }),
})

describe('eventReachedInvoice', () => {
  it('waits while the invoice is still processing the settled payment', () => {
    const before = state(InvoicePaymentStatus.PROCESSING)
    expect(eventReachedInvoice(before, state(InvoicePaymentStatus.PROCESSING))).toBe(false)
    expect(eventReachedInvoice(before, state(InvoicePaymentStatus.PAID))).toBe(true)
  })

  it('stops once a failure or a new transaction reaches it', () => {
    expect(
      eventReachedInvoice(state(InvoicePaymentStatus.PROCESSING), state(InvoicePaymentStatus.UNPAID))
    ).toBe(true)
    expect(
      eventReachedInvoice(state(InvoicePaymentStatus.PAID), state(InvoicePaymentStatus.PAID, 2))
    ).toBe(true)
    expect(
      eventReachedInvoice(state(InvoicePaymentStatus.UNPAID), state(InvoicePaymentStatus.UNPAID))
    ).toBe(false)
  })
})
