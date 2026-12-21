import { formatWalletAmount, walletTitle } from '@/features/credit/format'
import { useCustomerWallets } from '@/features/credit/useCustomerWallets'

/** The balance of each wallet; wallets apply at different moments, so never summed. */
export const useCustomerCreditBalances = (customerId: string, enabled: boolean) => {
  const query = useCustomerWallets(customerId, { enabled })
  return (query.data?.wallets ?? [])
    .filter(wallet => wallet.available !== 0n || wallet.pending !== 0n)
    .map(wallet => ({
      id: wallet.id,
      label: walletTitle(wallet),
      formatted: formatWalletAmount(wallet.live?.availableAfterUsage ?? wallet.available, wallet),
    }))
}
