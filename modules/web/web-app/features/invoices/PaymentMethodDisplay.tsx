import { Building, CreditCard, HelpCircle, Wallet } from 'lucide-react'

import { paymentMethodLabel } from '@/features/credit/paymentMethods'
import { CustomerPaymentMethod_PaymentMethodTypeEnum as CustomerType } from '@/rpc/api/customers/v1/models_pb'
import {
  PaymentMethodInfo,
  PaymentMethodInfo_PaymentMethodTypeEnum,
} from '@/rpc/api/invoices/v1/models_pb'

/** The customer payment method kind an invoice's payment names: a debit by its rail. */
const CUSTOMER_TYPE: Record<PaymentMethodInfo_PaymentMethodTypeEnum, CustomerType> = {
  [PaymentMethodInfo_PaymentMethodTypeEnum.CARD]: CustomerType.CARD,
  [PaymentMethodInfo_PaymentMethodTypeEnum.BANK_TRANSFER]: CustomerType.TRANSFER,
  [PaymentMethodInfo_PaymentMethodTypeEnum.WALLET]: CustomerType.OTHER,
  [PaymentMethodInfo_PaymentMethodTypeEnum.OTHER]: CustomerType.OTHER,
  [PaymentMethodInfo_PaymentMethodTypeEnum.DIRECT_DEBIT_SEPA]: CustomerType.DIRECT_DEBIT_SEPA,
  [PaymentMethodInfo_PaymentMethodTypeEnum.DIRECT_DEBIT_ACH]: CustomerType.DIRECT_DEBIT_ACH,
  [PaymentMethodInfo_PaymentMethodTypeEnum.DIRECT_DEBIT_BACS]: CustomerType.DIRECT_DEBIT_BACS,
}

interface PaymentMethodDisplayProps {
  paymentMethodInfo?: PaymentMethodInfo
  compact?: boolean
}

export const PaymentMethodDisplay = ({
  paymentMethodInfo,
  compact = false,
}: PaymentMethodDisplayProps) => {
  if (!paymentMethodInfo) {
    return <span className="text-sm">Manual</span>
  }

  const getIcon = () => {
    switch (paymentMethodInfo.paymentMethodType) {
      case PaymentMethodInfo_PaymentMethodTypeEnum.CARD:
        return <CreditCard className="w-4 h-4" />
      case PaymentMethodInfo_PaymentMethodTypeEnum.BANK_TRANSFER:
      case PaymentMethodInfo_PaymentMethodTypeEnum.DIRECT_DEBIT_SEPA:
      case PaymentMethodInfo_PaymentMethodTypeEnum.DIRECT_DEBIT_ACH:
      case PaymentMethodInfo_PaymentMethodTypeEnum.DIRECT_DEBIT_BACS:
        return <Building className="w-4 h-4" />
      case PaymentMethodInfo_PaymentMethodTypeEnum.WALLET:
        return <Wallet className="w-4 h-4" />
      default:
        return <HelpCircle className="w-4 h-4" />
    }
  }

  const getDisplayText = () =>
    paymentMethodInfo.paymentMethodType === PaymentMethodInfo_PaymentMethodTypeEnum.WALLET
      ? 'Digital wallet'
      : paymentMethodLabel({
          ...paymentMethodInfo,
          paymentMethodType:
            CUSTOMER_TYPE[paymentMethodInfo.paymentMethodType] ?? CustomerType.OTHER,
        })

  if (compact) {
    return (
      <div className="flex items-center gap-1.5 text-sm">
        {getIcon()}
        <span>{getDisplayText()}</span>
      </div>
    )
  }

  return (
    <div className="flex items-center gap-2">
      {getIcon()}
      <span className="font-medium">{getDisplayText()}</span>
    </div>
  )
}

export default PaymentMethodDisplay
