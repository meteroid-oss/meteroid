import { skipToken } from '@connectrpc/connect-query'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch } from '@md/ui'

import { SettingsRow } from '@/features/pricing/lines/Island'
import { useQuery } from '@/lib/connectrpc'
import { listBankAccounts } from '@/rpc/api/bankaccounts/v1/bankaccounts-BankAccountsService_connectquery'
import { getCustomerById } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { getInvoicingEntityProviders } from '@/rpc/api/invoicingentities/v1/invoicingentities-InvoicingEntitiesService_connectquery'

import type { PaymentChoice } from '@/features/subscriptions/paymentMethods'
import type { BankAccount } from '@/rpc/api/bankaccounts/v1/models_pb'

const accountName = (account: BankAccount) =>
  `${account.data?.bankName || 'Bank account'} (${account.data?.currency ?? ''})`

/** The invoicing entity of `customerId`'s payment providers and bank account. */
export const useCustomerPaymentProviders = (customerId?: string) => {
  const customerQuery = useQuery(
    getCustomerById,
    customerId ? { id: customerId } : skipToken
  )
  const invoicingEntityId = customerQuery.data?.customer?.invoicingEntityId
  const providersQuery = useQuery(
    getInvoicingEntityProviders,
    invoicingEntityId ? { id: invoicingEntityId } : skipToken
  )
  return {
    providers: providersQuery.data,
    loading: customerQuery.isLoading || providersQuery.isLoading,
  }
}

/**
 * Under the payment method picked: card and direct debit, each on or off, while the invoicing
 * entity offers both (one kept on); for a bank transfer, the account paid to.
 */
export const PaymentMethodRows = ({
  customerId,
  currency,
  value,
  onChange,
}: {
  customerId?: string
  /** The subscription's: only its accounts are offered. */
  currency?: string
  value: PaymentChoice
  onChange: (patch: Partial<PaymentChoice>) => void
}) => {
  const { providers } = useCustomerPaymentProviders(customerId)
  const bothOnline = !!providers?.cardProvider && !!providers?.directDebitProvider
  const bankAccounts = (
    useQuery(listBankAccounts, {}, { enabled: value.paymentMethodsType === 'bankTransfer' }).data
      ?.accounts ?? []
  ).filter(account => !currency || account.data?.currency === currency)
  const entityAccount = providers?.bankAccount

  if (value.paymentMethodsType === 'online' && bothOnline)
    return (
      <>
        <SettingsRow label="Card">
          <div className="flex justify-end">
            <Switch
              checked={value.cardEnabled}
              disabled={!value.directDebitEnabled}
              onCheckedChange={cardEnabled => onChange({ cardEnabled })}
              aria-label="Card"
            />
          </div>
        </SettingsRow>
        <SettingsRow label="Direct debit">
          <div className="flex justify-end">
            <Switch
              checked={value.directDebitEnabled}
              disabled={!value.cardEnabled}
              onCheckedChange={directDebitEnabled => onChange({ directDebitEnabled })}
              aria-label="Direct debit"
            />
          </div>
        </SettingsRow>
      </>
    )
  if (value.paymentMethodsType === 'bankTransfer')
    return (
      <SettingsRow label="Bank account">
        <Select
          value={value.bankAccountId ?? 'entity'}
          onValueChange={id => onChange({ bankAccountId: id === 'entity' ? undefined : id })}
        >
          <SelectTrigger aria-label="Bank account">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="entity">
              {entityAccount
                ? `Invoicing entity's · ${accountName(entityAccount)}`
                : "Invoicing entity's · none"}
            </SelectItem>
            {bankAccounts.map(account => (
              <SelectItem key={account.id} value={account.id}>
                {accountName(account)}
              </SelectItem>
            ))}
            {value.bankAccountId && !bankAccounts.some(a => a.id === value.bankAccountId) && (
              <SelectItem value={value.bankAccountId}>Saved bank account</SelectItem>
            )}
          </SelectContent>
        </Select>
      </SettingsRow>
    )
  return null
}
