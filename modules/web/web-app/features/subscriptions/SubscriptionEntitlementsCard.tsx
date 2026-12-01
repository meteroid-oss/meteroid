import { create } from '@bufbuild/protobuf'
import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
  Skeleton,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { HistoryIcon, Pencil, PlusIcon, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'

import { containedFramedTable } from '@/features/customers/cards/ContainedTableSection'
import { HistoryDialog } from '@/features/entitlements/rows/EntitlementRowsEditor'
import {
  type GrantAction,
  GrantsTable,
  type GrantsTableRow,
} from '@/features/entitlements/rows/GrantsTable'
import { RowSheet } from '@/features/entitlements/rows/RowSheet'
import { GrantValue, grantValueText, plainValue } from '@/features/entitlements/rows/grantDisplay'
import { inheritedValue } from '@/features/entitlements/rows/grantDraft'
import { useFeatures } from '@/features/entitlements/rows/useFeatures'
import { grantSourceText } from '@/features/subscriptions/grantSource'
import { useQuery } from '@/lib/connectrpc'
import { formatDateOnly } from '@/lib/utils/date'
import {
  deleteEntitlement,
  getResolvedEntitlementsForSubscription,
  listEntitlementsByEntity,
} from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'
import { EntitlementValueSchema } from '@/rpc/api/entitlements/v1/models_pb'
import { listGrants } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'

import type {
  Entitlement,
  Feature,
  ResolvedEntitlement,
  ResolvedOrigin,
} from '@/rpc/api/entitlements/v1/models_pb'
import type { SubscriptionGrant } from '@/rpc/api/offers/v1/offers_pb'

type Props = { subscriptionId: string; canEdit: boolean }
type Editing = { existing?: Entitlement; feature?: Feature; temporary?: boolean }

const untilText = (until: string | undefined) =>
  until ? ` until ${formatDateOnly(until.slice(0, 10))}` : ''

/** "Phase promotion · Standard until Jan 12, 2027", "Permanent override", "Override until …". */
const ownLabel = (row: Entitlement, grant: SubscriptionGrant | undefined) => {
  if (grant)
    return `${grant.phaseId ? 'Phase promotion' : grantSourceText(grant)}${grant.phaseId && grant.offerName ? ` · ${grant.offerName}` : ''}${untilText(grant.until ?? row.validUntil)}`
  return row.validUntil ? `Override${untilText(row.validUntil)}` : 'Permanent override'
}

const named = (kind: string, name: string | undefined) => (name ? `${kind} · ${name}` : kind)

function fromLabel(origin: ResolvedOrigin | undefined, subscriptionId: string): string {
  const entity = origin?.entity?.EntityId
  switch (entity?.case) {
    case 'featureId':
      return 'Default'
    case 'featureEveryoneId':
      return 'Default for everyone'
    case 'planId':
      return named('Plan', origin?.name)
    case 'planVersionId':
      return named('Plan version', origin?.name)
    case 'addOnId':
      return named('Add-on', origin?.name)
    case 'subscriptionId':
      return entity.value === subscriptionId ? 'Override' : named('Subscription', origin?.name)
    case 'quoteId':
      return named('Quote', origin?.name)
    case 'customerId':
      return 'Customer override'
    default:
      return '—'
  }
}

/** What the subscription gives, whoever decides it, with its own overrides editable. */
export const SubscriptionEntitlementsCard = ({ subscriptionId, canEdit }: Props) => {
  const owner = { case: 'subscriptionId', value: subscriptionId } as const
  const [editing, setEditing] = useState<Editing>()
  const [history, setHistory] = useState<Entitlement>()
  const [deleting, setDeleting] = useState<Entitlement>()

  const resolvedQuery = useQuery(getResolvedEntitlementsForSubscription, { subscriptionId })
  const ownQuery = useQuery(listEntitlementsByEntity, { entity: { EntityId: owner } })
  // The rows a grant wrote are the grant's: named after it, ended with it.
  const grants = useQuery(listGrants, { subscriptionId }).data?.grants ?? []
  const grantOf = (row: Entitlement) =>
    grants.find(grant =>
      grant.refs.some(ref => ref.target.case === 'entitlementId' && ref.target.value === row.id)
    )
  const resolved = (resolvedQuery.data?.entitlements ?? []).filter(r => r.feature?.id)
  const own = (ownQuery.data?.entitlements ?? []).filter(
    e => e.entity?.EntityId.case === 'subscriptionId' && !e.resourceId
  )
  const features = useFeatures([
    ...new Set([...resolved.map(r => r.feature!.id), ...own.map(e => e.featureId)]),
  ])
  const featureOf = (id: string) =>
    features.get(id) ?? ownQuery.data?.features.find(f => f.id === id)

  // Every service query, the resolved list included.
  const queryClient = useQueryClient()
  const deleteMutation = useMutation(deleteEntitlement, {
    onSuccess: () => {
      setDeleting(undefined)
      return queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: deleteEntitlement.parent,
          cardinality: undefined,
        }),
      })
    },
    onError: err => toast.error(err.message),
  })

  const ownActions = (rows: Entitlement[]): GrantAction[] =>
    rows.flatMap(e => {
      const feature = featureOf(e.featureId)
      const suffix = rows.length > 1 ? ` · ${grantValueText(e, feature, 'subscription')}` : ''
      if (grantOf(e))
        return [{ label: `History${suffix}`, icon: HistoryIcon, onSelect: () => setHistory(e) }]
      return [
        ...(canEdit && feature
          ? [
              {
                label: `Edit${suffix}`,
                icon: Pencil,
                onSelect: () => setEditing({ existing: e, feature }),
              },
            ]
          : []),
        { label: `History${suffix}`, icon: HistoryIcon, onSelect: () => setHistory(e) },
        ...(canEdit
          ? [
              {
                label: `Remove${suffix}`,
                icon: Trash2,
                destructive: true,
                onSelect: () => setDeleting(e),
              },
            ]
          : []),
      ]
    })

  const resolvedRow = (r: ResolvedEntitlement): GrantsTableRow => {
    const id = r.feature!.id
    const feature = featureOf(id)
    const rows = own.filter(e => e.featureId === id)
    const decidedBy = r.ownGrant && (r.ownGrant.decidingPlanName ?? 'another subscription')
    return {
      key: id,
      featureId: id,
      feature,
      featureName: r.feature!.name,
      product: r.feature!.product,
      value: (
        <span className="text-sm font-medium">
          {plainValue(create(EntitlementValueSchema, inheritedValue(r)), feature)}
        </span>
      ),
      when: (
        <div className="flex flex-col gap-0.5">
          <span className="text-sm">
            {r.origin?.entity?.EntityId.case === 'subscriptionId' &&
            r.origin.entity.EntityId.value === subscriptionId &&
            rows.length > 0
              ? rows.map(row => ownLabel(row, grantOf(row))).join(' · ')
              : fromLabel(r.origin, subscriptionId)}
          </span>
          {decidedBy && (
            <span className="text-xs text-muted-foreground">Decided by {decidedBy}</span>
          )}
        </div>
      ),
      actions:
        rows.length > 0
          ? ownActions(rows)
          : canEdit && feature
            ? [{ label: 'Override…', icon: Pencil, onSelect: () => setEditing({ feature }) }]
            : [],
    }
  }

  // Own rows that decide nothing now (not yet started, ended or conditional) stay reachable.
  const idle = own.filter(e => !resolved.some(r => r.feature!.id === e.featureId))
  const idleRows: GrantsTableRow[] = [...new Set(idle.map(e => e.featureId))].map(id => {
    const rows = idle.filter(e => e.featureId === id)
    const feature = featureOf(id)
    return {
      key: `own-${id}`,
      featureId: id,
      feature,
      value: <GrantValue row={rows[0]} feature={feature} source="subscription" />,
      when: (
        <div className="flex flex-col gap-0.5">
          <span className="text-sm">{ownLabel(rows[0], grantOf(rows[0]))}</span>
          <span className="text-xs text-muted-foreground">Not in effect</span>
        </div>
      ),
      actions: ownActions(rows),
    }
  })

  const loading = resolvedQuery.isLoading || ownQuery.isLoading
  const count = resolved.length
  if (!loading && count === 0 && idleRows.length === 0 && !canEdit) return null

  return (
    // A section of the page as the others: its title and action, then the table, which draws
    // its own frame (no card around it).
    <section className="flex flex-col gap-4">
      <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-1">
        <div className="flex min-w-0 flex-col gap-0.5">
          <h3 className="text-base font-medium leading-7 text-foreground">Entitlements</h3>
          <p className="text-[13px] leading-snug text-muted-foreground">
            {loading
              ? 'What this subscription gives'
              : `${count} ${count === 1 ? 'feature' : 'features'} · what this subscription gives, and where it comes from`}
          </p>
        </div>
        {canEdit && (
          <div className="flex items-center gap-2">
            <Button size="sm" variant="secondary" onClick={() => setEditing({ temporary: true })}>
              For a period…
            </Button>
            <Button size="sm" variant="secondary" hasIcon onClick={() => setEditing({})}>
              <PlusIcon size={14} /> Permanent override
            </Button>
          </div>
        )}
      </div>
      {loading ? (
        <Skeleton className="h-24 w-full" />
      ) : count + idleRows.length === 0 ? (
        <p className="rounded-lg border border-border px-4 py-6 text-center text-sm text-muted-foreground">
          No entitlements
        </p>
      ) : (
        <div className={containedFramedTable}>
          <GrantsTable
            whenLabel="From"
            rows={[...resolved.map(resolvedRow), ...idleRows].sort((a, b) =>
              (a.feature?.name ?? a.featureName ?? '').localeCompare(
                b.feature?.name ?? b.featureName ?? ''
              )
            )}
          />
        </div>
      )}
      {editing && <RowSheet owner={owner} {...editing} onClose={() => setEditing(undefined)} />}
      {history && (
        <HistoryDialog
          row={history}
          feature={featureOf(history.featureId)}
          source="subscription"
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
