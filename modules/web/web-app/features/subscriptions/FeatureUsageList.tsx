import { Badge, cn } from '@md/ui'
import { format } from 'date-fns'
import { Gauge } from 'lucide-react'

import { productSections } from '@/features/entitlements/productGroups'
import { usePathLabel } from '@/features/resources/hooks'
import { IconTile } from '@/features/subscriptions/IconTile'
import { UsageMeter } from '@/features/subscriptions/UsageMeter'
import { compactQuantity, formatQuantity, parseInstant } from '@/lib/utils/format'

import type { SubscriptionGrant } from '@/rpc/api/entitlements/v1/models_pb'
import type { SubscriptionFeatureUsage } from '@/rpc/api/subscriptions/v1/subscriptions_pb'

const RESET_LABEL: Record<string, string> = {
  calendar: 'calendar period',
  fixed_window: 'fixed window',
  sliding_window: 'sliding window',
  never: 'lifetime',
}

/**
 * What a limit does past it. A free trial bills no usage (the overage flag still reports usage
 * past the limit), so during one the note says when overage starts to be billed.
 */
export const limitBehaviorNote = (
  u: Pick<SubscriptionFeatureUsage, 'overageBehavior' | 'gracePct'>,
  freeTrialEnd?: Date
) => {
  if (u.overageBehavior === 'block') {
    return u.gracePct ? `Deny at limit + ${u.gracePct}% grace` : 'Deny at limit'
  }
  if (u.overageBehavior !== 'allow') return undefined
  return freeTrialEnd
    ? `Overage allowed · trial usage not billed until ${format(freeTrialEnd, 'd MMM')}`
    : 'Overage allowed'
}

/**
 * When another subscription decides the limit shown: what this one grants, and which decides,
 * e.g. "Grants 1k; Pro on the customer decides 10k".
 */
export const ownGrantNote = (
  grant: SubscriptionGrant | undefined,
  limit?: string,
  pathLabel: (path: string) => string = path => path
) => {
  if (!grant) return undefined
  const value = grant.value?.value
  const own =
    value?.case !== 'meteredValue'
      ? 'nothing of its own'
      : !value.value.enabled
        ? 'nothing'
        : value.value.limit
          ? compactQuantity(value.value.limit)
          : 'unlimited'
  const where = grant.decidingResourcePath
    ? `on ${pathLabel(grant.decidingResourcePath)}`
    : 'on the customer'
  const decides = limit ? `decides ${compactQuantity(limit)}` : 'decides'
  return `Grants ${own}; ${grant.decidingPlanName ?? 'another subscription'} ${where} ${decides}`
}

/** Most used first: the features closest to (or past) their limit lead. */
export const byUsage = (usage: SubscriptionFeatureUsage[]) =>
  [...usage].sort((a, b) => (b.pct ?? -1) - (a.pct ?? -1))

/**
 * Usage of limited features against their limits: a meter per feature with the projection, the
 * reset rule of limits not tied to the billing cycle, and hard limits.
 */
export const FeatureUsageList = ({
  usage,
  elapsedPct,
  details = true,
  freeTrialEnd,
  customerId,
  groupByProduct = true,
  layout = 'list',
}: {
  usage: SubscriptionFeatureUsage[]
  /** Names the resource of another subscription deciding a limit. */
  customerId?: string
  /** The cycle's elapsed share, marked on cycle-bound meters. */
  elapsedPct?: number
  /** Projection, reset rule and hard limit under each meter. */
  details?: boolean
  /** Set while the subscription is in a free trial: when it ends. */
  freeTrialEnd?: Date
  /** Off for a summary ranked across products, e.g. the most used meters. */
  groupByProduct?: boolean
  /**
   * `list`: stacked meters (a card's summary). `rows`: a row per feature in a section's box, its
   * name and notes, a wide bar and the numbers in columns (the subscription page).
   */
  layout?: 'list' | 'rows'
}) => {
  const pathLabel = usePathLabel(customerId)
  if (layout === 'rows') {
    const row = (u: SubscriptionFeatureUsage) => (
      <FeatureUsageRow
        key={u.featureId}
        usage={u}
        elapsedPct={elapsedPct}
        freeTrialEnd={freeTrialEnd}
        pathLabel={pathLabel}
      />
    )
    const rowSections = groupByProduct ? productSections(usage, u => u.product) : undefined
    return (
      <div className="flex flex-col">
        {rowSections ? (
          rowSections.map(section => (
            <section key={section.key} className="flex flex-col">
              <span className="border-b border-border bg-foreground/[0.02] py-2 pl-4 pr-6 text-xs font-medium text-muted-foreground">
                {section.label}
              </span>
              <ul className="flex flex-col">{section.items.map(row)}</ul>
            </section>
          ))
        ) : (
          <ul className="flex flex-col">{usage.map(row)}</ul>
        )}
      </div>
    )
  }
  const list = (items: SubscriptionFeatureUsage[]) => (
    <ul className="flex flex-col gap-3">
      {items.map(u => (
        <FeatureUsageItem
          key={u.featureId}
          usage={u}
          elapsedPct={elapsedPct}
          details={details}
          freeTrialEnd={freeTrialEnd}
          pathLabel={pathLabel}
        />
      ))}
    </ul>
  )
  const sections = groupByProduct ? productSections(usage, u => u.product) : undefined
  if (!sections) return list(usage)
  return (
    <div className="flex flex-col gap-4">
      {sections.map(section => (
        <section key={section.key} className="flex flex-col gap-2">
          <span className="text-xs font-medium text-muted-foreground">{section.label}</span>
          {list(section.items)}
        </section>
      ))}
    </div>
  )
}

const FeatureUsageItem = ({
  usage: u,
  elapsedPct,
  details,
  freeTrialEnd,
  pathLabel,
}: {
  usage: SubscriptionFeatureUsage
  elapsedPct?: number
  details: boolean
  freeTrialEnd?: Date
  pathLabel: (path: string) => string
}) => {
  const cycleBound = u.reset === 'billing_cycle'
  const resetsAt = u.resetsAt ? parseInstant(u.resetsAt) : undefined
  const nextReset =
    resetsAt && !Number.isNaN(resetsAt.getTime()) ? `, next on ${format(resetsAt, 'd MMM')}` : ''
  const notes = [
    u.projected &&
      u.limit &&
      `Projected ${compactQuantity(u.projected)} by ${cycleBound ? 'cycle end' : 'the next reset'}`,
    !cycleBound && `Resets per ${RESET_LABEL[u.reset] ?? u.reset}${nextReset}`,
    limitBehaviorNote(u, freeTrialEnd),
    u.groupBy && `Per ${u.groupBy}, highest shown`,
  ].filter(Boolean)
  const grant = ownGrantNote(u.ownGrant, u.limit, pathLabel)

  return (
    <li className="flex flex-col gap-1">
      {u.consumed === undefined ? (
        <span className="text-xs text-foreground">
          {u.featureName} <span className="text-muted-foreground">· Usage unavailable</span>
        </span>
      ) : u.limit ? (
        <UsageMeter
          featureName={u.featureName}
          consumed={u.consumed}
          limit={u.limit}
          pct={u.pct}
          elapsedPct={cycleBound ? elapsedPct : undefined}
          overageAllowed={u.overageBehavior === 'allow'}
        />
      ) : (
        <span className="text-xs text-foreground">
          {formatQuantity(u.consumed)} {u.featureName} used, no limit
        </span>
      )}
      {(u.refused || (details && notes.length > 0)) && (
        <span className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
          {u.refused && (
            <Badge variant="destructive" size="sm">
              Limit reached
            </Badge>
          )}
          {details && notes.join(' · ')}
        </span>
      )}
      {grant && <span className="text-xs text-muted-foreground">{grant}</span>}
    </li>
  )
}

/** Usage past the limit, near it, or within it: the bar's and the share's colour. */
const usageTone = (pct: number, overageAllowed: boolean) =>
  pct >= 100 && !overageAllowed ? 'over' : pct >= 100 ? 'soft' : pct >= 80 ? 'near' : 'ok'

/**
 * One feature as a row of the section's box: its name and what its limit does, a bar with the
 * cycle's elapsed share as a tick (ahead of it = burning fast), then used of limit and the share.
 */
const FeatureUsageRow = ({
  usage: u,
  elapsedPct,
  freeTrialEnd,
  pathLabel,
}: {
  usage: SubscriptionFeatureUsage
  elapsedPct?: number
  freeTrialEnd?: Date
  pathLabel: (path: string) => string
}) => {
  const cycleBound = u.reset === 'billing_cycle'
  const resetsAt = u.resetsAt ? parseInstant(u.resetsAt) : undefined
  const nextReset =
    resetsAt && !Number.isNaN(resetsAt.getTime()) ? `, next on ${format(resetsAt, 'd MMM')}` : ''
  const notes = [
    u.projected &&
      u.limit &&
      `Projected ${compactQuantity(u.projected)} by ${cycleBound ? 'cycle end' : 'the next reset'}`,
    !cycleBound && `Resets per ${RESET_LABEL[u.reset] ?? u.reset}${nextReset}`,
    limitBehaviorNote(u, freeTrialEnd),
    u.groupBy && `Per ${u.groupBy}, highest shown`,
  ].filter(Boolean)
  const grant = ownGrantNote(u.ownGrant, u.limit, pathLabel)

  const limitValue = u.limit ? Number(u.limit) : undefined
  const pct =
    u.pct ??
    (limitValue && u.consumed !== undefined ? (Number(u.consumed) / limitValue) * 100 : undefined)
  const tone = pct !== undefined ? usageTone(pct, u.overageBehavior === 'allow') : 'ok'
  const elapsed =
    cycleBound && elapsedPct !== undefined
      ? Math.round(Math.min(100, Math.max(0, elapsedPct)))
      : undefined

  return (
    <li className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-6 gap-y-2 border-b border-border py-4 pl-4 pr-6 last:border-b-0 md:grid-cols-[minmax(0,1fr)_minmax(140px,240px)_120px]">
      <div className="flex min-w-0 items-center gap-3">
        <IconTile>
          <Gauge />
        </IconTile>
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="flex min-w-0 items-center gap-2 text-[13px] text-foreground">
            <span className="truncate">{u.featureName}</span>
            {u.refused && (
              <Badge variant="destructive" size="sm">
                Limit reached
              </Badge>
            )}
          </span>
          {notes.length > 0 && (
            <span className="text-xs text-muted-foreground">{notes.join(' · ')}</span>
          )}
          {grant && <span className="text-xs text-muted-foreground">{grant}</span>}
        </div>
      </div>

      {/* The bar: on its own row below md, in the middle column from md. */}
      <div className="order-last col-span-2 md:order-none md:col-span-1">
        {u.limit && u.consumed !== undefined && pct !== undefined ? (
          <span
            role="progressbar"
            aria-label={`${compactQuantity(u.consumed)} of ${compactQuantity(u.limit)} ${u.featureName} used (${Math.round(pct)}%)${elapsed !== undefined ? `, period ${elapsed}% elapsed` : ''}`}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.min(100, Math.round(pct))}
            className="relative block h-1.5 w-full overflow-hidden rounded-full bg-foreground/[0.08]"
          >
            <span
              className={cn(
                'absolute inset-y-0 left-0 rounded-full',
                tone === 'over' ? 'bg-destructive' : tone === 'near' ? 'bg-warning' : 'bg-brand'
              )}
              style={{ width: `${Math.min(100, Math.max(0, pct))}%` }}
            />
            {elapsed !== undefined && (
              <span
                aria-hidden
                title={`Period ${elapsed}% elapsed`}
                className="absolute -inset-y-px w-0.5 bg-foreground/60"
                style={{ left: `${elapsed}%` }}
              />
            )}
          </span>
        ) : null}
      </div>

      <div className="flex flex-col items-end gap-0.5 text-right tabular-nums">
        {u.consumed === undefined ? (
          <span className="text-xs text-muted-foreground">Unavailable</span>
        ) : u.limit ? (
          <>
            <span className="text-[13px] text-foreground">
              {compactQuantity(u.consumed)}
              <span className="text-muted-foreground"> / {compactQuantity(u.limit)}</span>
            </span>
            <span
              className={cn(
                'text-xs',
                tone === 'over'
                  ? 'font-medium text-destructive'
                  : tone === 'near'
                    ? 'text-warning'
                    : 'text-muted-foreground'
              )}
            >
              {pct !== undefined ? `${Math.round(pct)}%` : ''}
              {tone === 'soft' && ' · over limit'}
            </span>
          </>
        ) : (
          <>
            <span className="text-[13px] text-foreground">{formatQuantity(u.consumed)}</span>
            <span className="text-xs text-muted-foreground">No limit</span>
          </>
        )}
      </div>
    </li>
  )
}
