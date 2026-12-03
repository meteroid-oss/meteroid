import { Badge, Skeleton, cn } from '@md/ui'
import { useMemo } from 'react'
import { Link } from 'react-router'

import { slotItems } from '@/edition'
import {
  FRAME_RULE_ABOVE,
  FrameSubhead,
  TabFrame,
  TabSection,
} from '@/features/customers/cards/TabSection'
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

const TONE_TAG: Record<HomeAttentionRow['tone'], 'destructive' | 'warning' | 'info'> = {
  critical: 'destructive',
  warning: 'warning',
  info: 'info',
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
    return <Skeleton height={150} className="w-full rounded-lg" />
  }

  // A member reading none of core's rows gets no card, not "Nothing needs attention".
  const coreWithheld =
    !readsCore || (query.data !== undefined && coreAttentionWithheld(query.data, standard))
  if (coreWithheld && groups.length === 0) return null

  const atStake = Number(query.data?.atStake ?? 0n)

  return (
    <TabSection
      title="Needs attention"
      actions={
        query.data &&
        atStake > 0 && (
          <span className="text-xs text-muted-foreground tabular-nums">
            {moneyFormatter(query.data.currency)(atStake)} at stake
          </span>
        )
      }
    >
      {groups.length === 0 && !query.isError ? (
        <p className="py-6 text-center text-[13px] text-muted-foreground">
          Nothing needs attention
        </p>
      ) : (
        <TabFrame>
          {groups.length > 0 && (
            // Pulled left, so the first column's divider falls under the frame's edge.
            <div className={cn('-ml-px grid', COLUMNS[groups.length])}>
              {groups.map(group => (
                <div key={group.id} className="min-w-0 border-l-[0.5px] border-foreground/[0.08]">
                  <FrameSubhead>{group.title}</FrameSubhead>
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
          {query.isError && (
            <LoadError
              onRetry={() => query.refetch()}
              className={cn(FRAME_RULE_ABOVE, 'px-3.5 py-2')}
            />
          )}
        </TabFrame>
      )}
    </TabSection>
  )
}

const AttentionRowLink = ({ row }: { row: HomeAttentionRow }) => {
  const basePath = useBasePath()
  return (
    <Link
      to={`${basePath}/${row.href}`}
      className={cn(
        FRAME_RULE_ABOVE,
        'flex flex-col gap-0.5 py-2.5 pl-3.5 pr-3 transition-colors hover:bg-foreground/[0.025] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring'
      )}
    >
      <span className="flex items-center gap-2">
        <span className="min-w-0 flex-1 truncate text-[13px] font-medium">{row.label}</span>
        <Badge variant={TONE_TAG[row.tone]} size="sm" className="tabular-nums">
          {formatCompactCount(row.count)}
        </Badge>
      </span>
      {row.detail && (
        <span className="truncate text-xs text-muted-foreground tabular-nums" title={row.detail}>
          {row.detail}
        </span>
      )}
    </Link>
  )
}
