import { Skeleton, cn } from '@md/ui'
import { useMemo } from 'react'
import { Link } from 'react-router'

import { slotItems } from '@/edition'
import { DashboardCard } from '@/features/dashboard/cards/DashboardCard'
import { LoadError } from '@/features/dashboard/home/LoadError'
import {
  ATTENTION_GROUPS,
  coreAttentionRows,
  coreAttentionWithheld,
  readsCoreAttention,
} from '@/features/dashboard/home/attentionRows'
import { formatCompactCount, moneyFormatter } from '@/features/dashboard/home/format'
import { useBasePath } from '@/hooks/useBasePath'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { homeAttention } from '@/rpc/api/stats/v1/stats-StatsService_connectquery'

import type { HomeAttentionRow } from '@/edition/types'

const TONE_DOT: Record<HomeAttentionRow['tone'], string> = {
  critical: 'bg-destructive',
  warning: 'bg-warning',
  info: 'bg-brand',
}

// Only as many columns as there are groups to show, up to 2 (medium) and 4 (wide).
const COLUMNS = [
  '',
  'grid-cols-1',
  'grid-cols-1 md:grid-cols-2',
  'grid-cols-1 md:grid-cols-2 xl:grid-cols-3',
  'grid-cols-1 md:grid-cols-2 xl:grid-cols-4',
]

// The edition's module list is fixed at build time: each render calls the same hooks in order.
const useModuleRows = (): HomeAttentionRow[] =>
  slotItems('home.attention').flatMap(source => source.useRows() ?? [])

export const AttentionCard = () => {
  const standard = !useIsExpressOrganization()
  const permissions = usePermissions()
  const readsCore = !permissions.isLoading && readsCoreAttention(permissions.has, standard)
  const query = useQuery(homeAttention, undefined, { enabled: readsCore })
  const moduleRows = useModuleRows()

  const coreRows = useMemo(
    () => (query.data ? coreAttentionRows(query.data, { standard }) : []),
    [query.data, standard]
  )
  const groups = ATTENTION_GROUPS.map(group => ({
    ...group,
    rows: [...coreRows, ...moduleRows].filter(row => row.group === group.id && row.count > 0),
  })).filter(group => group.rows.length > 0)

  if (permissions.isLoading || query.isLoading) {
    return <Skeleton height={150} className="w-full rounded-[6px]" />
  }

  // A member reading none of core's rows gets no card, not "Nothing needs attention".
  const coreWithheld =
    !readsCore || (query.data !== undefined && coreAttentionWithheld(query.data, standard))
  if (coreWithheld && groups.length === 0) return null

  const atStake = Number(query.data?.atStake ?? 0n)

  return (
    <DashboardCard className="p-0">
      <section aria-labelledby="home-attention-title">
        <div className="flex items-center gap-3 border-b border-border px-5 py-3">
          <h2 id="home-attention-title" className="flex-1 text-sm font-medium">
            Needs attention
          </h2>
          {query.data && atStake > 0 && (
            <span className="text-xs text-muted-foreground tabular-nums">
              {moneyFormatter(query.data.currency)(atStake)} at stake
            </span>
          )}
        </div>
        {groups.length > 0 && (
          <div className={cn('grid gap-x-6 gap-y-2 px-3 py-2', COLUMNS[groups.length])}>
            {groups.map(group => (
              <div key={group.id} className="min-w-0 py-1">
                <h3 className="px-2 pb-1 pt-1 text-[11px] font-medium uppercase tracking-wider text-muted-foreground">
                  {group.title}
                </h3>
                <ul>
                  {group.rows.map(row => (
                    <li key={row.id}>
                      <AttentionRowLink row={row} />
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </div>
        )}
        {query.isError ? (
          <LoadError onRetry={() => query.refetch()} className="px-5 py-4" />
        ) : (
          groups.length === 0 && (
            <p className="px-5 py-4 text-[13px] text-muted-foreground">Nothing needs attention</p>
          )
        )}
      </section>
    </DashboardCard>
  )
}

const AttentionRowLink = ({ row }: { row: HomeAttentionRow }) => {
  const basePath = useBasePath()
  return (
    <Link
      to={`${basePath}/${row.href}`}
      className="flex items-start gap-2.5 rounded-md px-2 py-2 transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      <span
        aria-hidden
        className={cn('mt-[6px] size-[7px] shrink-0 rounded-full', TONE_DOT[row.tone])}
      />
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="flex items-baseline gap-2">
          <span className="min-w-0 flex-1 truncate text-[13px] font-medium">{row.label}</span>
          <span className="font-display text-[13px] font-medium tabular-nums">
            {formatCompactCount(row.count)}
          </span>
        </span>
        {row.detail && (
          <span className="truncate text-xs text-muted-foreground tabular-nums" title={row.detail}>
            {row.detail}
          </span>
        )}
      </span>
    </Link>
  )
}
