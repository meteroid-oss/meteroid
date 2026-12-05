import { create } from '@bufbuild/protobuf'
import { timestampFromDate } from '@bufbuild/protobuf/wkt'
import { addDays, startOfDay } from 'date-fns'

import { ResolveFeatureRequestRequestSchema } from '@/rpc/api/featurerequests/v1/featurerequests_pb'
import {
  FeatureRequestSource,
  FeatureRequestStatus,
  RequestTargetKind,
} from '@/rpc/api/featurerequests/v1/models_pb'

import type { Actor } from '@/rpc/api/entitlements/v1/models_pb'
import type { ResolveFeatureRequestRequest } from '@/rpc/api/featurerequests/v1/featurerequests_pb'
import type { FeatureRequestItem, RequestTarget } from '@/rpc/api/featurerequests/v1/models_pb'

export const STATUS: Record<
  FeatureRequestStatus,
  { label: string; variant: 'info' | 'success' | 'secondary' }
> = {
  [FeatureRequestStatus.UNSPECIFIED]: { label: 'Unknown', variant: 'secondary' },
  [FeatureRequestStatus.OPEN]: { label: 'Open', variant: 'info' },
  [FeatureRequestStatus.ACCEPTED]: { label: 'Accepted', variant: 'success' },
  [FeatureRequestStatus.DECLINED]: { label: 'Declined', variant: 'secondary' },
}

export const SOURCE: Record<FeatureRequestSource, string> = {
  [FeatureRequestSource.UNSPECIFIED]: 'Unknown',
  [FeatureRequestSource.DASHBOARD]: 'Dashboard',
  [FeatureRequestSource.API]: 'API',
  [FeatureRequestSource.CLIENT]: 'App',
  [FeatureRequestSource.PORTAL]: 'Portal',
  [FeatureRequestSource.LICENSE]: 'License',
}

export const KIND_LABEL: Record<RequestTargetKind, string | undefined> = {
  [RequestTargetKind.UNSPECIFIED]: undefined,
  [RequestTargetKind.FEATURE]: undefined,
  [RequestTargetKind.PLAN]: 'Plan',
  [RequestTargetKind.ADD_ON]: 'Add-on',
  [RequestTargetKind.PRODUCT]: 'Product',
}

export const isFeature = (item: { target?: RequestTarget }) =>
  item.target?.kind === RequestTargetKind.FEATURE

/** "Plan", "Add-on" or "Product"; none for a feature. */
export const kindLabel = (item: { target?: RequestTarget }) =>
  item.target ? KIND_LABEL[item.target.kind] : undefined

export const itemName = (item: Pick<FeatureRequestItem, 'name' | 'code'>) => item.name || item.code

/** A requested value as read: `unlimited` capitalised, anything else as sent. */
export const valueLabel = (value: string) => (value === 'unlimited' ? 'Unlimited' : value)

/** What an item asks for beyond access: "→ 500 · 14-day trial", or "Plan · 14-day trial". */
export const itemAsk = (
  item: Pick<FeatureRequestItem, 'target' | 'requestedValue' | 'trialDays'>
) =>
  [
    kindLabel(item),
    isFeature(item) && item.requestedValue !== undefined && `→ ${valueLabel(item.requestedValue)}`,
    item.trialDays !== undefined && `${item.trialDays}-day trial`,
  ]
    .filter(Boolean)
    .join(' · ')

export const actorLabel = (
  actor: Actor | undefined,
  memberName: (id: string) => string | undefined
) => {
  switch (actor?.type) {
    case 'USER':
      return (actor.id && memberName(actor.id)) || 'User'
    case 'API_KEY':
      return 'API key'
    case 'OAUTH_APP':
      return 'App'
    case 'CUSTOMER':
      return 'Customer'
    case 'SYSTEM':
      return 'System'
    default:
      return undefined
  }
}

/** The end a trial of `days` would have from `from`: the start of that day. */
export const trialEnd = (days: number | undefined, from = new Date()) =>
  days === undefined ? undefined : startOfDay(addDays(from, days))

export interface GrantDraft {
  itemId: string
  grant: boolean
  /** Empty: the value asked for. */
  value: string
  /** Unset: after the trial asked for, else never. */
  validUntil?: Date
}

export const grantDraft = (item: FeatureRequestItem, now = new Date()): GrantDraft => ({
  itemId: item.id,
  grant: true,
  value: item.requestedValue ?? '',
  validUntil: trialEnd(item.trialDays, now),
})

/** Only a feature item can be granted an override; the rest the operator handles. */
export const grantDrafts = (items: FeatureRequestItem[], now = new Date()) =>
  items.filter(isFeature).map(item => grantDraft(item, now))

export type Decision =
  { kind: 'accept'; grants: GrantDraft[]; requested: FeatureRequestItem[] } | { kind: 'decline' }

/**
 * The resolve call: only the items granted, a value only when it differs from the one asked
 * for, and the customer's message only when the operator chose to send one.
 */
export const resolveRequest = (
  id: string,
  decision: Decision,
  note: string,
  notify: { on: boolean; message: string }
): ResolveFeatureRequestRequest => {
  const asked = new Map(
    decision.kind === 'accept' ? decision.requested.map(i => [i.id, i.requestedValue]) : []
  )
  const message = notify.message.trim()
  return create(ResolveFeatureRequestRequestSchema, {
    id,
    decision:
      decision.kind === 'accept'
        ? {
            case: 'accept',
            value: {
              grants: decision.grants
                .filter(g => g.grant)
                .map(g => {
                  const value = g.value.trim()
                  return {
                    itemId: g.itemId,
                    value: value && value !== asked.get(g.itemId) ? value : undefined,
                    validUntil: g.validUntil
                      ? timestampFromDate(startOfDay(g.validUntil))
                      : undefined,
                    neverEnds: !g.validUntil,
                  }
                }),
            },
          }
        : { case: 'decline', value: {} },
    note: note.trim() || undefined,
    notifyMessage: notify.on && message ? message : undefined,
  })
}
