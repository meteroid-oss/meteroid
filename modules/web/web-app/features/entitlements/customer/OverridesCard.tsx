import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Badge,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  cn,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { ChevronDown, MoreVertical, Plus, SlidersHorizontal } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { toast } from 'sonner'

import { useMembers } from '@/features/accounts/hooks/useMembers'
import {
  AddButton,
  FrameEmptyState,
  FrameGroup,
  FrameSkeleton,
  QuietButton,
  TabFrame,
  TabSection,
} from '@/features/customers/cards/TabSection'
import { overrideStatus } from '@/features/entitlements/customer/overrideStatus'
import { displayValue } from '@/features/entitlements/explain/display'
import {
  EFFECT,
  type Owner,
  clausesOf,
  conditionLabel,
  effectOf,
  levelKeyOf,
  levelLabel,
} from '@/features/entitlements/model'
import { productGroups } from '@/features/entitlements/productGroups'
import { RowSheet } from '@/features/entitlements/rows/RowSheet'
import { IslandRow } from '@/features/pricing/lines/Island'
import { ROW_MENU } from '@/features/pricing/lines/editorStyles'
import { useResourceTypes } from '@/features/resources/hooks'
import { usePermissions } from '@/hooks/usePermissions'
import { useQueryState } from '@/hooks/useQueryState'
import { useQuery } from '@/lib/connectrpc'
import {
  deleteEntitlement,
  listEntitlementsByEntity,
} from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'
import { parseUtc } from '@/utils/date'

import type { Actor, Entitlement, Feature } from '@/rpc/api/entitlements/v1/models_pb'

type Editing = { existing?: Entitlement; feature?: Feature; temporary?: boolean } | undefined

/** The customer-wide overrides; resource overrides live on each resource. */
export const OverridesCard = ({ customerId }: { customerId: string }) => {
  const canEdit = usePermissions().has('catalog:manage')
  const owner: Owner = { case: 'customerId', value: customerId }
  const query = useQuery(listEntitlementsByEntity, { entity: { EntityId: owner } })
  const [editing, setEditing] = useState<Editing>()
  const [removing, setRemoving] = useState<Entitlement>()
  const [showEnded, setShowEnded] = useState(false)
  const queryClient = useQueryClient()
  const remove = useMutation(deleteEntitlement, {
    onSuccess: () => {
      setRemoving(undefined)
      return queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listEntitlementsByEntity.parent,
          cardinality: undefined,
        }),
      })
    },
    onError: err => toast.error(err.message),
  })
  // `?override=temporary` opens a temporary override, once per navigation: closing the sheet
  // must not reopen it while the param is still in the URL.
  const [requested, setRequested] = useQueryState('override', '', { replace: true })
  const consumed = useRef(false)
  useEffect(() => {
    if (requested !== 'temporary') {
      consumed.current = false
      return
    }
    if (!canEdit || consumed.current) return
    consumed.current = true
    setEditing({ temporary: true })
    setRequested('')
  }, [requested, canEdit, setRequested])

  const features = new Map((query.data?.features ?? []).map(f => [f.id, f]))
  const now = Date.now()
  const rows = (query.data?.entitlements ?? [])
    .filter(e => !e.resourceId)
    .sort((a, b) =>
      (features.get(a.featureId)?.name ?? '').localeCompare(features.get(b.featureId)?.name ?? '')
    )
  const ended = rows.filter(e => overrideStatus(e, now) === 'ended')
  const active = rows.filter(e => !ended.includes(e))

  const item = (e: Entitlement) => (
    <OverrideItem
      key={e.id}
      row={e}
      feature={features.get(e.featureId)}
      now={now}
      onOpen={
        canEdit ? () => setEditing({ existing: e, feature: features.get(e.featureId) }) : undefined
      }
      onRemove={canEdit ? () => setRemoving(e) : undefined}
    />
  )
  const list = (items: Entitlement[]) => {
    const groups = productGroups(items, e => features.get(e.featureId)?.product)
    return groups.map(group => (
      <FrameGroup
        key={group.key}
        label={groups.length > 1 || group.product ? group.name : undefined}
      >
        {group.items.map(item)}
      </FrameGroup>
    ))
  }
  const add = () => setEditing({})

  return (
    <TabSection
      title="Overrides"
      actions={
        canEdit && (
          <>
            <QuietButton
              icon={<Plus size={14} />}
              title="Add an override that ends on a date"
              onClick={() => setEditing({ temporary: true })}
            >
              Temporary
            </QuietButton>
            {/* Without an override, the empty frame holds the add. */}
            {active.length > 0 && <AddButton label="Add override" onClick={add} />}
          </>
        )
      }
    >
      <TabFrame>
        {query.isLoading ? (
          <FrameSkeleton rows={2} />
        ) : query.error ? (
          <FrameEmptyState tone="destructive" title={query.error.rawMessage} />
        ) : (
          <>
            {active.length === 0 ? (
              <FrameEmptyState
                icon={SlidersHorizontal}
                title="No overrides"
                description="Raise a limit or switch a feature on for this customer alone."
                action={canEdit && <AddButton label="Add override" onClick={add} />}
              />
            ) : (
              list(active)
            )}
            {showEnded && ended.length > 0 && (
              <FrameGroup label="Ended">{ended.map(item)}</FrameGroup>
            )}
          </>
        )}
      </TabFrame>
      {!query.isLoading && ended.length > 0 && (
        <QuietButton
          className="-my-1 self-start px-0"
          icon={
            <ChevronDown
              size={14}
              className={cn('transition-transform', showEnded && 'rotate-180')}
            />
          }
          onClick={() => setShowEnded(v => !v)}
        >
          {showEnded ? 'Hide ended' : `Show ended (${ended.length})`}
        </QuietButton>
      )}

      {editing && <RowSheet owner={owner} {...editing} onClose={() => setEditing(undefined)} />}
      <AlertDialog open={!!removing} onOpenChange={open => !open && setRemoving(undefined)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              Remove the {removing ? (features.get(removing.featureId)?.name ?? '') : ''} override?
            </AlertDialogTitle>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={remove.isPending}
              onClick={() => removing && remove.mutate({ id: removing.id })}
            >
              Remove
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </TabSection>
  )
}

const OverrideItem = ({
  row,
  feature,
  now,
  onOpen,
  onRemove,
}: {
  row: Entitlement
  feature?: Feature
  now: number
  onOpen?: () => void
  onRemove?: () => void
}) => {
  const { byId: types } = useResourceTypes()
  const { byId: members } = useMembers()
  const clauses = clausesOf(row.condition)
  const level = levelKeyOf(row)
  const author = actorName(row.createdBy, id => members.get(id)?.displayName)
  const meta = [
    level !== 'feature' ? levelLabel(level, feature, types) : undefined,
    Object.keys(clauses).length ? `Only when ${conditionLabel(clauses, types)}` : undefined,
    author,
    row.reason && `“${row.reason}”`,
  ]
    .filter(Boolean)
    .join(' · ')
  const status = overrideStatus(row, now)
  const ended = status === 'ended'
  const name = feature?.name ?? row.featureId

  // The row opens the override; its ⋮ says so too.
  return (
    <div
      role={onOpen ? 'button' : undefined}
      tabIndex={onOpen ? 0 : undefined}
      onClick={onOpen}
      onKeyDown={e => {
        if (onOpen && e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
          e.preventDefault()
          onOpen()
        }
      }}
      className={cn(
        onOpen &&
          'cursor-pointer transition-colors hover:bg-foreground/[0.025] focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring'
      )}
    >
      <IslandRow title={name} meta={meta || undefined} muted={ended}>
        <span className="text-[13px] tabular-nums">
          <span className="text-muted-foreground">{EFFECT[effectOf(row)].label}</span>{' '}
          <span className={cn('font-medium', ended ? 'text-muted-foreground' : 'text-foreground')}>
            {displayValue(row.value, feature)}
          </span>
        </span>
        {status === 'endsSoon' ? (
          <Badge variant="warning" size="sm">
            {validity(row, now)}
          </Badge>
        ) : (
          <span className="w-[92px] text-right text-xs text-muted-foreground">
            {validity(row, now)}
          </span>
        )}
        {onOpen && (
          <DropdownMenu modal={false}>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                aria-label={`Options for the ${name} override`}
                className={ROW_MENU}
                onClick={e => e.stopPropagation()}
              >
                <MoreVertical size={14} />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" onClick={e => e.stopPropagation()}>
              <DropdownMenuItem onSelect={onOpen}>Edit override</DropdownMenuItem>
              {onRemove && (
                <DropdownMenuItem className="text-destructive" onSelect={onRemove}>
                  Remove override
                </DropdownMenuItem>
              )}
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </IslandRow>
    </div>
  )
}

const shortDate = (value: string) => {
  const date = parseUtc(value)
  return date.toLocaleDateString('en-US', {
    month: 'short',
    day: 'numeric',
    year: date.getFullYear() === new Date().getFullYear() ? undefined : 'numeric',
  })
}

const validity = (row: Entitlement, now: number) => {
  if (row.validFrom && parseUtc(row.validFrom).getTime() > now)
    return `Starts ${shortDate(row.validFrom)}`
  if (!row.validUntil) return 'No end'
  return parseUtc(row.validUntil).getTime() <= now
    ? `Ended ${shortDate(row.validUntil)}`
    : `Ends ${shortDate(row.validUntil)}`
}

const actorName = (actor: Actor | undefined, memberName: (id: string) => string | undefined) => {
  switch (actor?.type) {
    case 'USER':
      return (actor.id && memberName(actor.id)) || 'User'
    case 'API_KEY':
      return 'API key'
    case 'SYSTEM':
      return 'System'
    default:
      return undefined
  }
}
