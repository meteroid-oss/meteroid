import { formatMoney, signedPct } from '@/lib/utils/format'

import type { PendingScheduledEvent } from '@/rpc/api/subscriptions/v1/models_pb'

type PlanChangeEvent = Pick<PendingScheduledEvent, 'newPlanId' | 'newPlanName' | 'newPlanVersion'>
type PricedEvent = PlanChangeEvent &
  Partial<Pick<PendingScheduledEvent, 'currentAmount' | 'newAmount' | 'amountPeriodMonths'>>

/** "€10 → €12 a month, +20%": a period's recurring amounts before and after, as a month's. */
export const monthlyChangeText = (
  before: bigint | number | undefined,
  after: bigint | number | undefined,
  periodMonths: number | undefined,
  currency: string | undefined
): string | undefined => {
  if (before === undefined || after === undefined || !currency) return undefined
  const months = Math.max(1, periodMonths ?? 1)
  const [from, to] = [Number(before) / months, Number(after) / months]
  const pct = from === 0 ? '' : `, ${signedPct((to - from) / Math.abs(from))}`
  return `${formatMoney(Math.round(from), currency)} → ${formatMoney(Math.round(to), currency)} a month${pct}`
}

/** What a scheduled plan change moves to: another version of the plan held is named by its version. */
export const planChangeTarget = (
  event: PlanChangeEvent,
  planId: string | undefined
): { versionMove: boolean; name: string } =>
  planId !== undefined && event.newPlanId === planId
    ? {
        versionMove: true,
        name: event.newPlanVersion !== undefined ? `v${event.newPlanVersion}` : 'a new version',
      }
    : { versionMove: false, name: event.newPlanName ?? 'a new plan' }

/** The label of the day a scheduled plan change applies, as the term and key facts show it. */
export const planChangeLabel = (event: PlanChangeEvent, planId: string): string => {
  const { versionMove, name } = planChangeTarget(event, planId)
  return versionMove ? `Moves to ${name}` : `Changes to ${name}`
}

/** The title of a scheduled plan change's notice, a version move with its amounts when known. */
export const planChangeTitle = (
  event: PricedEvent,
  planId: string,
  on: string,
  currency?: string
): string => {
  const { versionMove, name } = planChangeTarget(event, planId)
  if (!versionMove) return `Plan change to ${name} scheduled for ${on}`
  const change = monthlyChangeText(
    event.currentAmount,
    event.newAmount,
    event.amountPeriodMonths,
    currency
  )
  return `Moves to ${name} on ${on}${change ? ` (${change})` : ''}`
}

/** A scheduled plan change among those a cancellation withdraws. */
export const planChangeItem = (event: PlanChangeEvent, planId: string | undefined): string => {
  const { versionMove, name } = planChangeTarget(event, planId)
  return versionMove ? `Move to ${name}` : `Plan change to "${name}"`
}
