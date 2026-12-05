import { Skeleton, cn } from '@md/ui'
import { useMemo } from 'react'
import { Link } from 'react-router'

import { slotItems } from '@/edition'
import { LoadError } from '@/features/dashboard/home/LoadError'
import {
  ATTENTION_GROUPS,
  coreAttentionRows,
  coreAttentionWithheld,
  readsCoreAttention,
} from '@/features/dashboard/home/attentionRows'
import { formatCount, moneyFormatter } from '@/features/dashboard/home/format'
import { BOX_HEAD, HAIR, HOME_BOX } from '@/features/dashboard/home/homeStyles'
import { useBasePath } from '@/hooks/useBasePath'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { homeAttention } from '@/rpc/api/stats/v1/stats-StatsService_connectquery'

import type { HomeAttentionRow } from '@/edition/types'

// As many columns as there are sections, at most 4; 2 on a medium screen, stacked on a phone.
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

/**
 * Needs attention, by who acts: Money, Blocked, Approvals, Customers, each a column split by
 * hairlines in one frame. A section or a row with nothing in it is left out; with nothing at all,
 * one line. Red dots only in Money, where money is at stake; the rest neutral.
 */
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
    return <Skeleton height={150} className="w-full rounded-md" />
  }

  // A member reading none of core's rows gets no card, not "Nothing needs attention".
  const coreWithheld =
    !readsCore || (query.data !== undefined && coreAttentionWithheld(query.data, standard))
  if (coreWithheld && groups.length === 0) return null

  // Money only: what is overdue or in payment recovery, each invoice counted once.
  const atStake = Number(query.data?.atStake ?? 0n)

  return (
    <section aria-labelledby="home-attention" className={HOME_BOX}>
      <div className={cn(BOX_HEAD, 'border-b-[0.5px]', HAIR)}>
        <h2 id="home-attention">Needs attention</h2>
        {query.data && atStake > 0 && (
          <span className="text-[13px] font-normal text-muted-foreground">
            <b className="font-medium tabular-nums text-foreground">
              {moneyFormatter(query.data.currency)(atStake)}
            </b>{' '}
            at stake
          </span>
        )}
      </div>
      {groups.length === 0 && !query.isError ? (
        <p className="px-4 py-6 text-center text-[13px] text-muted-foreground">
          Nothing needs attention
        </p>
      ) : (
        <>
          {groups.length > 0 && (
            // Hairlines between the columns; stacked, between the sections.
            <div className={cn('grid', COLUMNS[groups.length])}>
              {groups.map((group, i) => (
                <div key={group.id} className={cn('min-w-0 px-[18px] pb-1 pt-3.5', columnRules(i))}>
                  <h3 className="mb-2 text-[11px] uppercase tracking-[0.06em] text-muted-foreground">
                    {group.title}
                  </h3>
                  <ul>
                    {group.rows.map(row => (
                      <li key={row.id}>
                        <AttentionRowLink row={row} money={group.id === 'money'} />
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
              className={cn('border-t-[0.5px] px-4 py-2', HAIR)}
            />
          )}
        </>
      )}
    </section>
  )
}

/**
 * The hairlines around column `i`: stacked, one above each but the first; two across, one left of
 * the second and above the second row; four across, one left of each but the first.
 */
const columnRules = (i: number) =>
  cn(
    HAIR,
    i > 0 && 'border-t-[0.5px]',
    i === 1 && 'md:border-t-0',
    i % 2 === 1 && 'md:border-l-[0.5px]',
    i >= 2 && 'xl:border-t-0',
    i > 0 && 'xl:border-l-[0.5px]'
  )

/** A row: its dot, its name and value, one short line under them. */
const AttentionRowLink = ({ row, money }: { row: HomeAttentionRow; money: boolean }) => {
  const basePath = useBasePath()
  return (
    <Link
      to={`${basePath}/${row.href}`}
      className="-mx-2 mb-1.5 grid grid-cols-[7px_minmax(0,1fr)_auto] items-baseline gap-x-2.5 gap-y-0.5 rounded-[5px] px-2 py-1.5 transition-colors hover:bg-foreground/[0.04] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
    >
      <span
        aria-hidden
        className={cn(
          'size-[7px] self-center rounded-full',
          money ? 'bg-tag-destructive' : 'bg-foreground/15'
        )}
      />
      <span className="truncate text-[13px] font-medium">{row.label}</span>
      <span className="text-[13px] tabular-nums">{row.value ?? formatCount(row.count)}</span>
      {row.detail && (
        <span
          className="col-start-2 col-end-4 truncate text-xs text-muted-foreground tabular-nums"
          title={row.detail}
        >
          {row.detail}
        </span>
      )}
    </Link>
  )
}
