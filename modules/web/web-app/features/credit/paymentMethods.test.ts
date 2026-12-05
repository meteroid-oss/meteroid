import { create, type MessageInitShape } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  CustomerPaymentMethodSchema,
  CustomerPaymentMethod_PaymentMethodTypeEnum as PmType,
} from '@/rpc/api/customers/v1/models_pb'

import { paymentMethodLabel, paymentMethodParts } from './paymentMethods'

const method = (fields: MessageInitShape<typeof CustomerPaymentMethodSchema>) =>
  create(CustomerPaymentMethodSchema, fields)

describe('paymentMethodLabel', () => {
  it('names a card by its brand and last four digits', () => {
    expect(
      paymentMethodLabel(
        method({ paymentMethodType: PmType.CARD, cardBrand: 'visa', cardLast4: '4242' })
      )
    ).toBe('Visa •••• 4242')
    expect(paymentMethodLabel(method({ paymentMethodType: PmType.CARD, cardLast4: '4242' }))).toBe(
      'Card •••• 4242'
    )
    expect(paymentMethodLabel(method({ paymentMethodType: PmType.CARD, cardBrand: ' ' }))).toBe(
      'Card'
    )
  })

  it('names a bank method by its kind and account hint', () => {
    expect(
      paymentMethodLabel(
        method({ paymentMethodType: PmType.DIRECT_DEBIT_SEPA, accountNumberHint: '0009' })
      )
    ).toBe('SEPA Direct Debit •••• 0009')
    expect(paymentMethodLabel(method({ paymentMethodType: PmType.DIRECT_DEBIT_ACH }))).toBe(
      'ACH Direct Debit'
    )
    expect(
      paymentMethodLabel(method({ paymentMethodType: PmType.TRANSFER, accountNumberHint: '' }))
    ).toBe('Bank transfer')
    expect(paymentMethodLabel(method({ paymentMethodType: PmType.OTHER }))).toBe('Payment method')
  })
})

describe('paymentMethodParts', () => {
  it('splits the name from the masked digits', () => {
    expect(
      paymentMethodParts(
        method({ paymentMethodType: PmType.DIRECT_DEBIT_BACS, accountNumberHint: '1234' })
      )
    ).toEqual({ name: 'Bacs Direct Debit', digits: '•••• 1234' })
  })
})
