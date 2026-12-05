import type { PendingScheduledEvent } from '@/rpc/api/subscriptions/v1/models_pb'

type PlanChangeEvent = Pick<PendingScheduledEvent, 'newPlanId' | 'newPlanName' | 'newPlanVersion'>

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

/** The title of a scheduled plan change's notice. */
export const planChangeTitle = (event: PlanChangeEvent, planId: string, on: string): string => {
  const { versionMove, name } = planChangeTarget(event, planId)
  return versionMove ? `Moves to ${name} on ${on}` : `Plan change to ${name} scheduled for ${on}`
}

/** A scheduled plan change among those a cancellation withdraws. */
export const planChangeItem = (event: PlanChangeEvent, planId: string | undefined): string => {
  const { versionMove, name } = planChangeTarget(event, planId)
  return versionMove ? `Move to ${name}` : `Plan change to "${name}"`
}
