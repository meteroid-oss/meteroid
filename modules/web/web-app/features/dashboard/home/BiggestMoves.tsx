import { cn } from '@md/ui'
import { keepPreviousData } from '@tanstack/react-query'
import { Link } from 'react-router'

import { Sparkline } from '@/components/charts/Sparkline'
import { FrameEmpty } from '@/features/customers/cards/ContainedTableSection'
import {
  FRAME_RULE_ABOVE,
  FrameSkeleton,
  TabFrame,
  TabSection,
} from '@/features/customers/cards/TabSection'
import { LoadError } from '@/features/dashboard/home/LoadError'
import { moneyFormatter, signedMoney } from '@/features/dashboard/home/format'
import { HOME_RANGE_PROTO } from '@/features/dashboard/home/range'
import { useBasePath } from '@/hooks/useBasePath'
import { useQuery } from '@/lib/connectrpc'
import { HomeMoveReason } from '@/rpc/api/stats/v1/home_pb'
import { homeMovers } from '@/rpc/api/stats/v1/stats-StatsService_connectquery'

import type { Money } from '@/features/dashboard/home/format'
import type { HomeRangeKey } from '@/features/dashboard/home/range'
import type { HomeMover } from '@/rpc/api/stats/v1/home_pb'

const PER_SIDE = 3

const reasonLabel = ({ reason, planName }: HomeMover): string => {
  const plan = planName ? ` · ${planName}` : ''
  switch (reason) {
    case HomeMoveReason.NEW:
      return `New${plan}`
    case HomeMoveReason.REACTIVATION:
      return `Reactivated${plan}`
    case HomeMoveReason.UPGRADE:
      return planName ? `Upgrade to ${planName}` : 'Upgrade'
    case HomeMoveReason.DOWNGRADE:
      return planName ? `Downgrade to ${planName}` : 'Downgrade'
    case HomeMoveReason.EXPANSION:
      return 'Expansion'
    case HomeMoveReason.CONTRACTION:
      return 'Contraction'
    case HomeMoveReason.CHURN:
      return `Cancelled${plan}`
  }
}

export const BiggestMoves = ({ range, className }: { range: HomeRangeKey; className?: string }) => {
  const query = useQuery(
    homeMovers,
    { range: HOME_RANGE_PROTO[range], limit: PER_SIDE },
    { placeholderData: keepPreviousData }
  )
  const data = query.data
  const movers = data ? [...data.gains, ...data.losses] : []
  const money = moneyFormatter(data?.currency ?? '')

  return (
    <TabSection title="Biggest moves" className={cn('min-w-0', className)}>
      <TabFrame>
        {query.isLoading ? (
          <FrameSkeleton rows={PER_SIDE * 2} />
        ) : query.isError ? (
          <LoadError
            onRetry={() => query.refetch()}
            className={cn(FRAME_RULE_ABOVE, 'px-3.5 py-2')}
          />
        ) : movers.length === 0 ? (
          <FrameEmpty>No MRR movements</FrameEmpty>
        ) : (
          <ul>
            {movers.map(mover => (
              <li key={mover.customerId}>
                <MoverRow mover={mover} money={money} />
              </li>
            ))}
          </ul>
        )}
      </TabFrame>
    </TabSection>
  )
}

const MoverRow = ({ mover, money }: { mover: HomeMover; money: Money }) => {
  const basePath = useBasePath()
  const change = Number(mover.change)
  const trend = mover.trend.map(Number)
  return (
    <Link
      to={`${basePath}/customers/${mover.customerId}`}
      className={cn(
        FRAME_RULE_ABOVE,
        'flex items-center gap-3 py-2.5 pl-3.5 pr-3 transition-colors hover:bg-foreground/[0.025] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring'
      )}
    >
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="truncate text-[13px] font-medium">{mover.customerName}</span>
        <span className="truncate text-xs text-muted-foreground">{reasonLabel(mover)}</span>
      </span>
      <span aria-hidden className="w-[52px] shrink-0 text-muted-foreground">
        {trend.length > 1 && <Sparkline values={trend} height={20} />}
      </span>
      <span
        className={cn(
          'w-[76px] shrink-0 text-right text-[13px] tabular-nums',
          change > 0 ? 'text-success' : change < 0 ? 'text-destructive' : 'text-muted-foreground'
        )}
      >
        {signedMoney(money, change)}
      </span>
    </Link>
  )
}
