import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { PaymentMethodsConfigSchema } from '@/rpc/api/subscriptions/v1/models_pb'

import { paymentChoiceOf, paymentMethodsConfigOf, paymentMethodsPatch } from './paymentMethods'

const toAccount = create(PaymentMethodsConfigSchema, {
  config: { case: 'bankTransfer', value: { bankAccountId: 'ba_1' } },
})
const cardOnly = create(PaymentMethodsConfigSchema, {
  config: {
    case: 'online',
    value: { config: { card: { enabled: true }, directDebit: { enabled: false } } },
  },
})

describe('a subscription’s payment methods, edited', () => {
  it('are read whole: its bank account, its methods turned off', () => {
    expect(paymentChoiceOf(toAccount)).toEqual(
      expect.objectContaining({ paymentMethodsType: 'bankTransfer', bankAccountId: 'ba_1' })
    )
    expect(paymentChoiceOf(cardOnly)).toEqual(
      expect.objectContaining({
        paymentMethodsType: 'online',
        cardEnabled: true,
        directDebitEnabled: false,
      })
    )
    expect(paymentChoiceOf(undefined)).toEqual({
      paymentMethodsType: 'online',
      cardEnabled: true,
      directDebitEnabled: true,
    })
  })

  it('are left out of the edit when unchanged, so nothing stored is lost', () => {
    expect(paymentMethodsPatch(toAccount, paymentChoiceOf(toAccount))).toBeUndefined()
    expect(paymentMethodsPatch(cardOnly, paymentChoiceOf(cardOnly))).toBeUndefined()
    expect(paymentMethodsPatch(undefined, paymentChoiceOf(undefined))).toBeUndefined()
  })

  it('are written whole once changed', () => {
    const other = paymentMethodsPatch(toAccount, {
      ...paymentChoiceOf(toAccount),
      bankAccountId: 'ba_2',
    })
    expect(other?.config).toEqual({
      case: 'bankTransfer',
      value: expect.objectContaining({ bankAccountId: 'ba_2' }),
    })
    const online = paymentMethodsPatch(toAccount, {
      ...paymentChoiceOf(toAccount),
      paymentMethodsType: 'online',
    })
    expect(online?.config.case).toBe('online')
    const both = paymentMethodsPatch(cardOnly, {
      ...paymentChoiceOf(cardOnly),
      directDebitEnabled: true,
    })
    expect(both?.config.case === 'online' && both.config.value.config).toBeUndefined()
  })

  it('round-trip through their stored shape', () => {
    expect(paymentChoiceOf(paymentMethodsConfigOf(paymentChoiceOf(cardOnly)))).toEqual(
      paymentChoiceOf(cardOnly)
    )
    expect(paymentChoiceOf(paymentMethodsConfigOf(paymentChoiceOf(toAccount)))).toEqual(
      paymentChoiceOf(toAccount)
    )
  })
})
