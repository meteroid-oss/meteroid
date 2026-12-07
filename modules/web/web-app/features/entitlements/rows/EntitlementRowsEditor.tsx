import { createConnectQueryKey, skipToken, useMutation } from '@connectrpc/connect-query'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Badge,
  Button,
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Skeleton,
  cn,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { HelpCircle, HistoryIcon, Pencil, PlusIcon, Trash2 } from 'lucide-react'
import { type ReactNode, useMemo, useState } from 'react'
import { toast } from 'sonner'

import { framedList } from '@/features/customers/cards/ContainedTableSection'
import { FrameEmptyState, FrameSkeleton, TabFrame } from '@/features/customers/cards/TabSection'
import { creditGrantOf, creditsUnusable } from '@/features/entitlements/creditGrants'
import {
  type LevelKey,
  type Owner,
  type Source,
  isDefaultSource,
  levelKeyOf,
  sourceOf,
} from '@/features/entitlements/model'
import {
  type GrantAction,
  GrantsTable,
  type GrantsTableRow,
} from '@/features/entitlements/rows/GrantsTable'
import { type RowScope, RowSheet } from '@/features/entitlements/rows/RowSheet'
import {
  CreditAmounts,
  GrantValue,
  GrantWhen,
  isOverrideSource,
} from '@/features/entitlements/rows/grantDisplay'
import { ADD_BUTTON, SECTION_TITLE } from '@/features/pricing/lines/editorStyles'
import { useQuery } from '@/lib/connectrpc'
import {
  deleteEntitlement,
  listEntitlementHistory,
  listEntitlementsByEntity,
} from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'
import { parseAndFormatDateTime } from '@/utils/date'

import type { CreditGrant, Entitlement, Feature } from '@/rpc/api/entitlements/v1/models_pb'

type Props = RowScope & {
  canEdit?: boolean
  /** Per row, when some rows stay editable without `canEdit`: a plan's rows on a published version. */
  canEditRow?: (row: Entitlement) => boolean
  /** Empty when the parent already titles the section: only the add action renders. */
  title?: string
  /** Replaces the title, on the add action's line. */
  heading?: ReactNode
  /** Between the header and the rows. */
  children?: ReactNode
  emptyText?: string
  onEvaluate?: (feature: Feature) => void
  /** A secondary label of limits counted from a metric, by metric id ("Paid with credit"). */
  metricLabels?: Map<string, string>
  /** Fixes the feature of new entitlements, e.g. a feature's own defaults. */
  feature?: Feature
  /** Rows of several owners in one list, each labelled; new rows pick theirs from the add menu. */
  reaches?: Reach[]
  /** Where new rows go when `canEdit` is off, e.g. a published plan's rows for all its versions. */
  addAs?: Reach
}

/** One owner of a merged list: a feature's defaults for everyone, or for its product's holders. */
export type Reach = { owner: Owner; label: string; addable?: boolean }

type Editing = { existing?: Entitlement; feature?: Feature; owner?: Owner } | undefined

/** A row, or the credits a plan version's or add-on's charges grant of a credit limit it has no row of. */
type Item = { featureId: string; row: Entitlement } | { featureId: string; credits: CreditGrant }

const levelRank = (k: LevelKey) => (k === 'feature' ? 0 : k === 'customer' ? 1 : 2)

export const EntitlementRowsEditor = ({
  canEdit = true,
  canEditRow,
  title = 'Entitlements',
  heading,
  children,
  emptyText = 'No entitlements',
  onEvaluate,
  metricLabels,
  feature: fixedFeature,
  reaches,
  addAs,
  ...scope
}: Props) => {
  const [editing, setEditing] = useState<Editing>()
  const [history, setHistory] = useState<Entitlement>()
  const [deleting, setDeleting] = useState<Entitlement>()
  const source = sourceOf(scope.owner, scope.resource?.id)

  const query = useQuery(listEntitlementsByEntity, { entity: { EntityId: scope.owner } })
  const other = reaches?.find(r => r.owner.case !== scope.owner.case)?.owner
  const otherQuery = useQuery(
    listEntitlementsByEntity,
    other ? { entity: { EntityId: other } } : skipToken
  )
  const entitlements = useMemo(
    () => [...(query.data?.entitlements ?? []), ...(otherQuery.data?.entitlements ?? [])],
    [query.data, otherQuery.data]
  )
  const features = useMemo(
    () =>
      new Map(
        [...(query.data?.features ?? []), ...(otherQuery.data?.features ?? [])].map(f => [f.id, f])
      ),
    [query.data, otherQuery.data]
  )
  const reachOf = (e: Entitlement) =>
    reaches?.find(r => r.owner.case === e.entity?.EntityId.case)?.label
  const ownerOf = (e: Entitlement): Owner | undefined =>
    reaches && e.entity?.EntityId.case ? (e.entity.EntityId as Owner) : undefined
  const addable = reaches?.filter(r => r.addable !== false) ?? []
  const creditGrants = useMemo(() => query.data?.creditGrants ?? [], [query.data])
  const items = useMemo<Item[]>(() => {
    const name = (featureId: string) => features.get(featureId)?.name ?? featureId
    const rows = entitlements.filter(e => e.resourceId === scope.resource?.id)
    const credits = creditGrants.filter(
      g =>
        creditGrantOf([g], g.featureId, scope.owner) && !rows.some(e => e.featureId === g.featureId)
    )
    return [
      ...rows.map(row => ({ featureId: row.featureId, row })),
      ...credits.map(grant => ({ featureId: grant.featureId, credits: grant })),
    ].sort((a, b) => {
      const byFeature =
        name(a.featureId).localeCompare(name(b.featureId)) || a.featureId.localeCompare(b.featureId)
      if (byFeature || !('row' in a) || !('row' in b)) return byFeature
      return (
        levelRank(levelKeyOf(a.row)) - levelRank(levelKeyOf(b.row)) ||
        levelKeyOf(a.row).localeCompare(levelKeyOf(b.row)) ||
        a.row.createdAt.localeCompare(b.row.createdAt)
      )
    })
  }, [entitlements, creditGrants, features, scope.owner, scope.resource?.id])

  const ownRows = useMemo(
    () => entitlements.filter(e => e.resourceId === scope.resource?.id),
    [entitlements, scope.resource?.id]
  )

  const queryClient = useQueryClient()
  const deleteMutation = useMutation(deleteEntitlement, {
    onSuccess: () => {
      setDeleting(undefined)
      return queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listEntitlementsByEntity.parent,
          cardinality: undefined,
        }),
      })
    },
    onError: err => toast.error(err.message),
  })

  const allVersions = (e: Entitlement) =>
    scope.owner.case === 'planVersionId' && e.entity?.EntityId.case === 'planId' ? (
      <Badge variant="secondary" size="sm" className="font-normal">
        All versions
      </Badge>
    ) : undefined

  const loading = query.isLoading || otherQuery.isLoading
  const empty = !loading && items.length === 0
  const addControl = !canEdit ? (
    addAs ? (
      <Button
        size="sm"
        variant="secondary"
        hasIcon
        className={cn('h-7 pl-1.5 pr-2.5', ADD_BUTTON)}
        onClick={() => setEditing({ feature: fixedFeature, owner: addAs.owner })}
      >
        <PlusIcon size={14} /> {addAs.label}
      </Button>
    ) : null
  ) : addable.length > 1 ? (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          size="sm"
          variant="secondary"
          hasIcon
          className={cn('h-7 pl-1.5 pr-2.5', ADD_BUTTON)}
        >
          <PlusIcon size={14} /> Add default
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {addable.map(r => (
          <DropdownMenuItem
            key={r.owner.case}
            onSelect={() => setEditing({ feature: fixedFeature, owner: r.owner })}
          >
            {r.label}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  ) : (
    <Button
      size="sm"
      variant="secondary"
      hasIcon
      className={cn('h-7 pl-1.5 pr-2.5', ADD_BUTTON)}
      onClick={() => setEditing({ feature: fixedFeature, owner: addable[0]?.owner })}
    >
      <PlusIcon size={14} />{' '}
      {isDefaultSource(source)
        ? 'Add default'
        : isOverrideSource(source)
          ? 'Add override'
          : 'Add entitlement'}
    </Button>
  )
  // Empty, the add sits in the empty frame instead of the heading.
  const headingAdd = empty ? null : addControl

  return (
    <section className="flex flex-col gap-3">
      {(heading || title || headingAdd) && (
        <div
          className={cn(
            'flex min-h-7 items-center gap-2',
            heading || title ? 'justify-between' : 'justify-end'
          )}
        >
          {heading ?? (title && <h3 className={SECTION_TITLE}>{title}</h3>)}
          {headingAdd}
        </div>
      )}
      {children}

      {loading ? (
        <TabFrame>
          <FrameSkeleton rows={2} />
        </TabFrame>
      ) : empty ? (
        <TabFrame>
          <FrameEmptyState title={emptyText} action={addControl} className="py-8" />
        </TabFrame>
      ) : (
        <GrantsTable
          rows={items.map((item, i): GrantsTableRow => {
            const feature = features.get(item.featureId)
            // A credit limit's credits are the owner's, whatever its rows: they show on its first row.
            const creditGrant =
              items[i - 1]?.featureId === item.featureId
                ? undefined
                : creditGrantOf(creditGrants, item.featureId, scope.owner)
            if (!('row' in item))
              return {
                key: `credits:${item.featureId}`,
                featureId: item.featureId,
                feature,
                value: (
                  <div className="flex flex-col gap-1">
                    <Badge variant="warning" size="sm">
                      Not granted
                    </Badge>
                    <CreditAmounts grant={item.credits} feature={feature} />
                  </div>
                ),
                when: <span className="text-[13px] text-muted-foreground">—</span>,
                actions:
                  canEdit && feature
                    ? [{ label: 'Grant', icon: PlusIcon, onSelect: () => setEditing({ feature }) }]
                    : [],
              }
            const e = item.row
            const metricLabel = feature?.limit?.metricId
              ? metricLabels?.get(feature.limit.metricId)
              : undefined
            const editable = canEditRow ? canEditRow(e) : canEdit
            const actions: GrantAction[] = [
              ...(editable && feature
                ? [
                    {
                      label: 'Edit',
                      icon: Pencil,
                      onSelect: () => setEditing({ existing: e, feature, owner: ownerOf(e) }),
                    },
                  ]
                : []),
              { label: 'History', icon: HistoryIcon, onSelect: () => setHistory(e) },
              ...(onEvaluate && feature
                ? [
                    {
                      label: 'Why this value…',
                      icon: HelpCircle,
                      onSelect: () => onEvaluate(feature),
                    },
                  ]
                : []),
              ...(editable
                ? [
                    {
                      label: 'Remove',
                      icon: Trash2,
                      destructive: true,
                      onSelect: () => setDeleting(e),
                    },
                  ]
                : []),
            ]
            return {
              key: e.id,
              featureId: e.featureId,
              feature,
              value: (
                <GrantValue
                  row={e}
                  feature={feature}
                  source={source}
                  metricLabel={metricLabel}
                  creditGrant={creditGrant}
                  creditsOff={creditsUnusable(creditGrant, ownRows)}
                />
              ),
              when: (
                <GrantWhen
                  row={e}
                  badges={
                    reachOf(e) ? (
                      <Badge variant="outline" size="sm" className="font-normal">
                        {reachOf(e)}
                      </Badge>
                    ) : (
                      allVersions(e)
                    )
                  }
                />
              ),
              actions,
            }
          })}
        />
      )}

      {editing && (
        <RowSheet
          {...scope}
          {...editing}
          owner={editing.owner ?? scope.owner}
          onClose={() => setEditing(undefined)}
        />
      )}
      {history && (
        <HistoryDialog
          row={history}
          feature={features.get(history.featureId)}
          source={source}
          onClose={() => setHistory(undefined)}
        />
      )}
      <AlertDialog open={!!deleting} onOpenChange={open => !open && setDeleting(undefined)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Remove this entitlement?</AlertDialogTitle>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={deleteMutation.isPending}
              onClick={() => deleting && deleteMutation.mutate({ id: deleting.id })}
            >
              Remove
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  )
}

const actorLabel = (type: string) => {
  if (type === 'API_KEY') return 'API key'
  const words = type.toLowerCase().replace(/_/g, ' ')
  return words.charAt(0).toUpperCase() + words.slice(1)
}

/** Every revision: an edit revokes the open row and inserts its successor. */
export const HistoryDialog = ({
  row,
  feature,
  source,
  onClose,
}: {
  row: Entitlement
  feature?: Feature
  source: Source
  onClose: () => void
}) => {
  const query = useQuery(listEntitlementHistory, row.id ? { id: row.id } : skipToken)
  return (
    <Dialog open onOpenChange={open => !open && onClose()}>
      <DialogContent size="lg">
        <DialogHeader>
          <DialogTitle>History · {feature?.name ?? row.featureId}</DialogTitle>
        </DialogHeader>
        {query.isLoading ? (
          <Skeleton className="h-24 w-full" />
        ) : (
          <ol className={framedList}>
            {(query.data?.entitlements ?? []).map(revision => (
              <li
                key={`${revision.updatedAt}-${revision.revokedAt ?? 'open'}`}
                className="flex items-start justify-between gap-4 px-4 py-3"
              >
                <div className="flex min-w-0 flex-col gap-1.5">
                  <GrantValue row={revision} feature={feature} source={source} />
                  <GrantWhen row={revision} />
                  {revision.reason && (
                    <span className="text-xs text-muted-foreground">{revision.reason}</span>
                  )}
                </div>
                <div className="flex shrink-0 flex-col items-end gap-1 text-xs text-muted-foreground">
                  <Badge variant={revision.revokedAt ? 'outline' : 'secondary'} size="sm">
                    {revision.revokedAt ? 'Replaced' : 'Current'}
                  </Badge>
                  <span>{parseAndFormatDateTime(revision.updatedAt)}</span>
                  {revision.createdBy && (
                    <span title={revision.createdBy.id}>{actorLabel(revision.createdBy.type)}</span>
                  )}
                </div>
              </li>
            ))}
          </ol>
        )}
      </DialogContent>
    </Dialog>
  )
}
