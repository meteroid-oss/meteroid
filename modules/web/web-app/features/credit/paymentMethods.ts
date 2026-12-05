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
