import { Badge, Skeleton, Tooltip, TooltipContent, TooltipTrigger, cn } from '@md/ui'
import { ChevronRightIcon, ListChecks } from 'lucide-react'
import { type KeyboardEvent, useState } from 'react'

import {
  FrameEmptyState,
  FrameGroup,
  FrameSkeleton,
  TabFrame,
  TabSection,
  UsageMeter,
} from '@/features/customers/cards/TabSection'
import { CreditsLeft } from '@/features/entitlements/CreditsLeft'
import { ComputationTrace } from '@/features/entitlements/explain/ComputationTrace'
import { EvaluateFor } from '@/features/entitlements/explain/EvaluateFor'
import {
  type Target,
  targetRequest,
} from '@/features/entitlements/explain/checkRequest'
import {
  displayValue,
  isOffValue,
  isOnValue,
  sourceLabel,
} from '@/features/entitlements/explain/display'
import { subscriptionName, useExplain } from '@/features/entitlements/explain/useExplain'
import {
  isAppCounted,
  isCreditCounted,
  isLimit,
  kindLabel,
  reasonLabel,
} from '@/features/entitlements/model'
import { productGroups } from '@/features/entitlements/productGroups'
import { formatDecimalGrouped } from '@/features/entitlements/utils'
import { lower, useResourceSubscriptions, useResourceTypes } from '@/features/resources/hooks'
import { useQuery } from '@/lib/connectrpc'
import {
  getEntitlementSnapshot,
  listFeatures,
} from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'
import {
  CalendarUnit,
  CheckReason,
  type Feature,
  FeatureKind,
  type FeaturePolicy,
  FeatureStatus,
  PolicyResets,
  type SnapshotFeature,
  type SnapshotLevel,
} from '@/rpc/api/entitlements/v1/models_pb'
import { parseAndFormatDate } from '@/utils/date'

import type { ResourceType } from '@/rpc/api/resources/v1/models_pb'

type Props = {
  customerId: string
  customerName: string
  creditPaid: Set<string>
}

export const EffectiveEntitlementsCard = ({ customerId, customerName, creditPaid }: Props) => {
  const { types, byId: typesById } = useResourceTypes()
  const [target, setTarget] = useState<Target>({ kind: 'customer' })
  const [expanded, setExpanded] = useState<Set<string>>(new Set())
  const evaluated: Target = target

  const snapshot = useQuery(getEntitlementSnapshot, { customerId, ...targetRequest(evaluated) })
  const featuresQuery = useQuery(listFeatures, {
    pagination: { page: 0, perPage: 500 },
    statuses: [FeatureStatus.ACTIVE, FeatureStatus.DISABLED],
  })
  const features = new Map((featuresQuery.data?.features ?? []).map(f => [f.id, f]))
  const rows = [...(snapshot.data?.features ?? [])].sort((a, b) =>
    (a.feature?.name ?? '').localeCompare(b.feature?.name ?? '')
  )

  const toggle = (id: string) =>
    setExpanded(prev => {
      const next = new Set(prev)
      if (!next.delete(id)) next.add(id)
      return next
    })

  const groups = productGroups(rows, sf => sf.feature?.product)

  return (
    <TabSection
      title="Effective entitlements"
      actions={
        types.length > 0 && (
          <div className="flex items-center gap-2">
            <span className="text-xs text-muted-foreground">Evaluate for</span>
            <EvaluateFor
              customerId={customerId}
              customerName={customerName}
              value={target}
              onChange={setTarget}
            />
          </div>
        )
      }
    >
      <TabFrame>
        {snapshot.isLoading || featuresQuery.isLoading ? (
          <FrameSkeleton />
        ) : snapshot.error ? (
          <FrameEmptyState tone="destructive" title={snapshot.error.rawMessage} />
        ) : rows.length === 0 ? (
          <FrameEmptyState
            icon={ListChecks}
            title="No entitlements"
            description="Features come from the customer's plans and add-ons, and from overrides."
          />
        ) : (
          groups.map(group => (
            <FrameGroup
              key={group.key}
              label={groups.length > 1 || group.product ? group.name : undefined}
            >
              {group.items.map(sf => {
                const id = sf.feature?.id ?? ''
                return (
                  <FeatureRow
                    key={id}
                    snapshot={sf}
                    feature={features.get(id)}
                    target={evaluated}
                    customerId={customerId}
                    customerName={customerName}
                    paidWithCredit={creditPaid.has(id)}
                    expanded={expanded.has(id)}
                    onToggle={() => toggle(id)}
                    types={typesById}
                  />
                )
              })}
            </FrameGroup>
          ))
        )}
      </TabFrame>
    </TabSection>
  )
}

type RowProps = {
  snapshot: SnapshotFeature
  feature?: Feature
  target: Target
  customerId: string
  customerName: string
  paidWithCredit: boolean
  expanded: boolean
  onToggle: () => void
  types: Map<string, ResourceType>
}

const ownLevelOf = <L extends Pick<SnapshotLevel, 'resourceTypeId'>>(
  levels: L[],
  feature?: Feature
) =>
  levels.find(
    l => (l.resourceTypeId ?? undefined) === (feature?.levelResourceTypeId ?? undefined)
  ) ?? levels[0]

const FeatureRow = ({
  snapshot: sf,
  feature,
  target,
  customerId,
  customerName,
  paidWithCredit,
  expanded,
  onToggle,
  types,
}: RowProps) => {
  const trace = useExplain(customerId, sf.feature?.code, target, expanded && !!feature)
  const subscriptions = useResourceSubscriptions(customerId)
  const own = ownLevelOf(sf.levels, feature)

  const from = (() => {
    if (own?.origin) return sourceLabel(own.origin)
    const deciding = own?.decidingSubscriptionId
      ? subscriptions.byId.get(own.decidingSubscriptionId)
      : undefined
    return deciding ? `Subscription · ${subscriptionName(deciding)}` : undefined
  })()

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault()
      onToggle()
    }
  }

  const meta = [feature ? kindLabel(feature) : undefined, from].filter(Boolean).join(' · ')

  return (
    <div className="border-t-[0.5px] border-foreground/[0.08]">
      <div
        role="button"
        tabIndex={0}
        aria-expanded={expanded}
        onClick={onToggle}
        onKeyDown={onKeyDown}
        className="flex min-h-12 cursor-pointer items-start gap-3 py-2.5 pl-3.5 pr-2 transition-colors hover:bg-foreground/[0.025] focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring"
      >
        <div className="flex min-w-0 flex-1 flex-col gap-0.5 pt-px">
          <div className="flex min-w-0 items-baseline gap-2">
            <span className="truncate text-[13px] font-medium text-foreground">
              {sf.feature?.name}
            </span>
            <span className="truncate font-mono text-[11px] text-faint-foreground">
              {sf.feature?.code}
            </span>
          </div>
          {meta && <span className="truncate text-xs text-muted-foreground">{meta}</span>}
        </div>
        <div className="w-[220px] shrink-0 pt-px">
          <ValueCell
            snapshot={sf}
            own={own}
            feature={feature}
            types={types}
            paidWithCredit={paidWithCredit}
          />
        </div>
        <span className="flex size-7 shrink-0 items-center justify-center text-muted-foreground">
          <ChevronRightIcon
            size={15}
            className={cn('transition-transform', expanded && 'rotate-90')}
            aria-hidden
          />
        </span>
      </div>
      {expanded && (
        <div className="px-3.5 pb-3.5">
          {!feature ? null : trace.isLoading ? (
            <Skeleton className="h-24 w-full" />
          ) : trace.error ? (
            <p className="text-[13px] text-destructive">{trace.error.rawMessage}</p>
          ) : (
            trace.data && (
              <ComputationTrace
                data={trace.data}
                feature={feature}
                customerId={customerId}
                customerName={customerName}
                target={target}
              />
            )
          )}
        </div>
      )}
    </div>
  )
}

const hasReason = (l: Pick<SnapshotLevel, 'reason'> | undefined) =>
  l?.reason !== undefined && l.reason !== CheckReason.UNSPECIFIED

const levelName = (
  l: SnapshotLevel,
  feature: Feature | undefined,
  types: Map<string, ResourceType>
) => {
  const type = l.resourceTypeId ? types.get(l.resourceTypeId) : undefined
  const own = feature?.levelResourceTypeId ? types.get(feature.levelResourceTypeId) : undefined
  return type ? `Per ${lower(type.name)}` : own ? `Across all ${lower(own.pluralName)}` : 'Customer'
}

const ValueCell = ({
  snapshot: sf,
  own,
  feature,
  types,
  paidWithCredit,
}: {
  snapshot: SnapshotFeature
  own: SnapshotLevel | undefined
  feature: Feature | undefined
  types: Map<string, ResourceType>
  paidWithCredit: boolean
}) => {
  const ownType = feature?.levelResourceTypeId ? types.get(feature.levelResourceTypeId) : undefined
  const others = sf.levels.filter(l => l !== own && (l.value || hasReason(l)))
  const usage = isLimit(feature) && own?.used !== undefined ? own : undefined
  const credits = isCreditCounted(feature)
  const remaining = credits && !isOffValue(sf.value) ? own?.remaining : undefined

  const reached = usage !== undefined && own?.reason === CheckReason.LIMIT_REACHED && !!sf.value

  return (
    <div className="flex min-w-0 flex-col items-end gap-1 text-right">
      <div className="flex flex-wrap items-center justify-end gap-1.5">
        {paidWithCredit && (
          <Badge variant="info" size="sm">
            Paid with credit
          </Badge>
        )}
        {reached && (
          <Badge variant="destructive" size="sm">
            Limit reached
          </Badge>
        )}
        {!sf.value && hasReason(own) ? (
          <Badge
            variant={own?.reason === CheckReason.RESOURCE_REQUIRED ? 'warning' : 'secondary'}
            size="sm"
          >
            {reasonLabel(own?.reason, ownType, credits)}
          </Badge>
        ) : remaining !== undefined ? (
          <CreditsLeft
            feature={feature}
            remaining={remaining}
            className="text-[13px] font-medium"
          />
        ) : feature?.kind === FeatureKind.BOOLEAN || isOnValue(sf.value) ? (
          <Badge variant={isOnValue(sf.value) ? 'success' : 'secondary'} size="sm">
            {isOnValue(sf.value) ? 'On' : 'Off'}
          </Badge>
        ) : (
          <span
            className={cn(
              'text-[13px] font-medium tabular-nums',
              (!sf.value || isOffValue(sf.value)) && 'text-muted-foreground'
            )}
          >
            {usage
              ? usageLabel(usage)
              : sf.value
                ? displayValue(sf.value, feature)
                : feature?.kind === FeatureKind.VALUE
                  ? '—'
                  : 'Off'}
          </span>
        )}
      </div>
      {usage && <UsageBar level={usage} appCounted={isAppCounted(feature)} />}
      {isLimit(feature) && own?.usageUnavailable && (
        <span className="text-xs text-muted-foreground">
          {reasonLabel(CheckReason.USAGE_UNAVAILABLE, ownType)}
        </span>
      )}
      {others.map(l => (
        <span key={`${l.resourceTypeId ?? ''}:${l.path}`} className="text-xs text-muted-foreground">
          {levelName(l, feature, types)}:{' '}
          {hasReason(l) && !l.value
            ? reasonLabel(l.reason, l.resourceTypeId ? types.get(l.resourceTypeId) : undefined)
            : `${l.used !== undefined ? `${formatDecimalGrouped(l.used)} / ` : ''}${displayValue(l.value, feature)}`}
        </span>
      ))}
    </div>
  )
}

/** The level's limit, when a metered value sets one. */
const limitOf = (level: SnapshotLevel) => {
  const metered = level.value?.value.case === 'meteredValue' ? level.value.value.value : undefined
  return metered?.enabled ? metered.limit : undefined
}

/** "187,420 / 250,000", or "18 used" without a limit. */
const usageLabel = (level: SnapshotLevel) => {
  const limit = limitOf(level)
  return limit
    ? `${formatDecimalGrouped(level.used ?? '0')} / ${formatDecimalGrouped(limit)}`
    : `${formatDecimalGrouped(level.used ?? '0')} used`
}

/** The level's usage against its limit as a meter, and when it resets. */
const UsageBar = ({ level, appCounted }: { level: SnapshotLevel; appCounted: boolean }) => {
  const limit = limitOf(level)
  const used = Number(level.used ?? 0)
  const pct = limit && Number(limit) > 0 ? (used / Number(limit)) * 100 : limit ? 100 : undefined
  const resets = appCounted ? undefined : resetsLabel(level.policy)

  return (
    <div className="flex w-full flex-col items-end gap-1">
      <UsageMeter pct={pct} label={usageLabel(level)} />
      {resets && (
        <span className="text-[11px] text-muted-foreground">
          {level.resetAt ? (
            <Tooltip>
              <TooltipTrigger asChild>
                <span className="underline decoration-dotted underline-offset-2">
                  {capitalize(resets)}
                </span>
              </TooltipTrigger>
              <TooltipContent>{parseAndFormatDate(level.resetAt)}</TooltipContent>
            </Tooltip>
          ) : (
            capitalize(resets)
          )}
        </span>
      )}
    </div>
  )
}

const capitalize = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

const UNIT: Record<CalendarUnit, [adverb: string, noun: string]> = {
  [CalendarUnit.HOUR]: ['hourly', 'hour'],
  [CalendarUnit.DAY]: ['daily', 'day'],
  [CalendarUnit.WEEK]: ['weekly', 'week'],
  [CalendarUnit.MONTH]: ['monthly', 'month'],
  [CalendarUnit.YEAR]: ['yearly', 'year'],
}

const resetsLabel = (p: FeaturePolicy | undefined) => {
  if (!p) return undefined
  const [adverb, noun] = UNIT[p.period?.unit ?? CalendarUnit.MONTH]
  const n = p.period?.interval ?? 1
  const span = n === 1 ? noun : `${n} ${noun}s`
  switch (p.resets) {
    case PolicyResets.UNSPECIFIED:
    case PolicyResets.BILLING_CYCLE:
      return 'resets each billing period'
    case PolicyResets.CALENDAR:
    case PolicyResets.FIXED:
      return n === 1 ? `resets ${adverb}` : `resets every ${span}`
    case PolicyResets.SLIDING:
      return `over the last ${span}`
    case PolicyResets.NEVER:
      return undefined
  }
}
