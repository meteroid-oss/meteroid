import { CustomerPaymentMethod_PaymentMethodTypeEnum as PmType } from '@/rpc/api/customers/v1/models_pb'

import type { CustomerPaymentMethod } from '@/rpc/api/customers/v1/models_pb'

type PaymentMethodFields = Pick<
  CustomerPaymentMethod,
  'paymentMethodType' | 'cardBrand' | 'cardLast4' | 'accountNumberHint'
>

const KIND_NAMES: Record<PmType, string> = {
  [PmType.CARD]: 'Card',
  [PmType.TRANSFER]: 'Bank transfer',
  [PmType.DIRECT_DEBIT_SEPA]: 'SEPA Direct Debit',
  [PmType.DIRECT_DEBIT_ACH]: 'ACH Direct Debit',
  [PmType.DIRECT_DEBIT_BACS]: 'Bacs Direct Debit',
  [PmType.OTHER]: 'Payment method',
}

/** Its name and masked digits ("Visa", "•••• 4242"), worded as the server's label. */
export const paymentMethodParts = (method: PaymentMethodFields) => {
  const card = method.paymentMethodType === PmType.CARD
  const brand = method.cardBrand?.trim()
  const name =
    card && brand
      ? brand[0].toUpperCase() + brand.slice(1)
      : (KIND_NAMES[method.paymentMethodType] ?? KIND_NAMES[PmType.OTHER])
  const last = card ? method.cardLast4 : method.accountNumberHint
  return { name, digits: last ? `•••• ${last}` : undefined }
}

/** As the customer knows it: "Visa •••• 4242", "SEPA Direct Debit •••• 0009". */
export const paymentMethodLabel = (method: PaymentMethodFields) => {
  const { name, digits } = paymentMethodParts(method)
  return digits ? `${name} ${digits}` : name
}

const DIRECT_DEBITS = [PmType.DIRECT_DEBIT_SEPA, PmType.DIRECT_DEBIT_ACH, PmType.DIRECT_DEBIT_BACS]

/**
 * The method a customer is charged with: the default, else, while a first payment is in flight,
 * the direct debit when it is the only method on file (its mandate becomes the default once that
 * payment settles), else unnamed: which method the payment is drawn on is not known here.
 */
export const chargedMethodLabel = <M extends PaymentMethodFields & { id: string }>(
  methods: M[],
  currentId: string | undefined,
  processing: boolean
): string | undefined => {
  const current = methods.find(m => m.id === currentId)
  if (current) return paymentMethodLabel(current)
  if (!processing) return undefined
  const debits = methods.filter(m => DIRECT_DEBITS.includes(m.paymentMethodType))
  return debits.length === 1 && methods.length === 1
    ? `${paymentMethodLabel(debits[0])} · first payment processing`
    : 'the method on file · first payment processing'
}
