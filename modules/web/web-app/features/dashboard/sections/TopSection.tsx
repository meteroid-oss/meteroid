import { useQuery } from '@connectrpc/connect-query'

import { StatCard } from '@/features/dashboard/cards/StatCard'
import { TRIALS_ENDING_DAYS } from '@/features/subscriptions/trial/trialList'
import { generalStats } from '@/rpc/api/stats/v1/stats-StatsService_connectquery'

export const TopSection = () => {
  const stats = useQuery(generalStats)
  const states = stats.data?.subscriptionStates
  const loading = !stats.isFetched
  const notStarted = Number(states?.pending ?? 0)
  const endingSoon = Number(states?.trialsEndingSoon ?? 0)

  return (
    <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
      <StatCard
        title="Paying subscriptions"
        detailPath="subscriptions?status=active"
        value={states ? states.paying.toString() : 'No data'}
        secondaryValue={notStarted > 0 ? `+${notStarted} not started` : undefined}
        loading={loading}
      />
      <StatCard
        title="Trials in progress"
        detailPath={endingSoon > 0 ? 'subscriptions?trial=ending' : 'subscriptions?status=trialing'}
        value={states ? states.trialing.toString() : 'No data'}
        secondaryValue={
          endingSoon > 0 ? `${endingSoon} ending in ${TRIALS_ENDING_DAYS} days` : undefined
        }
        loading={loading}
      />
      <StatCard
        title="Pending invoices"
        detailPath="invoices?status=FINALIZED&payment_status=UNPAID"
        value={stats.data?.pendingInvoices?.count?.toString() ?? 'No data'}
        loading={loading}
      />
    </div>
  )
}
