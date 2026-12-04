import { create } from '@bufbuild/protobuf'

import {
  BankTransferSchema,
  ExternalSchema,
  OnlinePaymentSchema,
  PaymentMethodsConfigSchema,
} from '@/rpc/api/subscriptions/v1/models_pb'

import type { PaymentMethodsConfig } from '@/rpc/api/subscriptions/v1/models_pb'

export type PaymentMethodsType = 'online' | 'bankTransfer' | 'external'

/** How a subscription is paid, as its settings edit it. */
export interface PaymentChoice {
  paymentMethodsType: PaymentMethodsType
  // Online: each method on unless turned off (both on: the invoicing entity's, as they change).
  cardEnabled: boolean
  directDebitEnabled: boolean
  // Bank transfer: unset, the invoicing entity's account.
  bankAccountId?: string
}

/** A subscription's stored payment methods as a choice; none stored: online, both methods on. */
export const paymentChoiceOf = (config?: PaymentMethodsConfig): PaymentChoice => {
  const choice: PaymentChoice = {
    paymentMethodsType: 'online',
    cardEnabled: true,
    directDebitEnabled: true,
  }
  switch (config?.config.case) {
    case 'online': {
      const methods = config.config.value.config
      return {
        ...choice,
        cardEnabled: methods?.card?.enabled ?? true,
        directDebitEnabled: methods?.directDebit?.enabled ?? true,
      }
    }
    case 'bankTransfer':
      return {
        ...choice,
        paymentMethodsType: 'bankTransfer',
        bankAccountId: config.config.value.bankAccountId,
      }
    case 'external':
      return { ...choice, paymentMethodsType: 'external' }
    default:
      return choice
  }
}

/**
 * How the subscription is paid: online with the invoicing entity's methods (each one turned off
 * here, if any), by bank transfer to an account (the entity's unless picked), or outside.
 */
export const paymentMethodsConfigOf = (choice: PaymentChoice): PaymentMethodsConfig => {
  switch (choice.paymentMethodsType) {
    case 'online':
      return create(PaymentMethodsConfigSchema, {
        config: {
          case: 'online',
          value: create(
            OnlinePaymentSchema,
            choice.cardEnabled && choice.directDebitEnabled
              ? {}
              : {
                  config: {
                    card: { enabled: choice.cardEnabled },
                    directDebit: { enabled: choice.directDebitEnabled },
                  },
                }
          ),
        },
      })
    case 'bankTransfer':
      return create(PaymentMethodsConfigSchema, {
        config: {
          case: 'bankTransfer',
          value: create(BankTransferSchema, { bankAccountId: choice.bankAccountId }),
        },
      })
    case 'external':
      return create(PaymentMethodsConfigSchema, {
        config: { case: 'external', value: create(ExternalSchema) },
      })
  }
}

const samePayment = (a: PaymentChoice, b: PaymentChoice) =>
  a.paymentMethodsType === b.paymentMethodsType &&
  (a.paymentMethodsType !== 'online' ||
    (a.cardEnabled === b.cardEnabled && a.directDebitEnabled === b.directDebitEnabled)) &&
  (a.paymentMethodsType !== 'bankTransfer' || a.bankAccountId === b.bankAccountId)

/** The payment methods an edit writes: none when unchanged, so the stored ones stay as they are. */
export const paymentMethodsPatch = (
  stored: PaymentMethodsConfig | undefined,
  edited: PaymentChoice
): PaymentMethodsConfig | undefined =>
  samePayment(paymentChoiceOf(stored), edited) ? undefined : paymentMethodsConfigOf(edited)
