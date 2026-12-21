import { skipToken } from '@connectrpc/connect-query'

import { refetchWhileStale } from '@/features/credit/walletStatus'
import { useQuery } from '@/lib/connectrpc'
import { listCustomerWallets } from '@/rpc/api/wallets/v1/wallets-WalletsService_connectquery'

/** The customer's wallets, asked again while any balance is still updating. */
export const useCustomerWallets = (
  customerId: string | undefined,
  options: { enabled?: boolean; staleTime?: number } = {}
) =>
  useQuery(listCustomerWallets, customerId ? { customerId } : skipToken, {
    ...options,
    refetchInterval: query =>
      refetchWhileStale(!!query.state.data?.wallets.some(wallet => wallet.live?.stale)),
  })
