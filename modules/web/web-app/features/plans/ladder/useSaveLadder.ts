import { Code, ConnectError, Transport } from '@connectrpc/connect'
import { callUnaryMethod, useTransport } from '@connectrpc/connect-query'
import { QueryClient, useQueryClient } from '@tanstack/react-query'
import { useCallback, useSyncExternalStore } from 'react'
import { useParams } from 'react-router'
import { toast } from 'sonner'

import { LADDER_CHANGED, invalidateLadder } from '@/features/plans/ladder/useAddToPricingPage'
import { setSelfServeLadder } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'

/** A product line's saves: `expected` is the ladder the server holds before the next one. */
interface Saving {
  context?: string
  expected: string[]
  shown: string[]
  queued?: string[]
  /** What the queued order does, said once it lands. */
  notes: string[]
}

// Out of any component: a save in flight lands even if the page is left.
const saving = new Map<string, Saving>()
let shown: Record<string, string[]> = {}
const listeners = new Set<() => void>()

const publish = () => {
  shown = Object.fromEntries([...saving].map(([familyId, line]) => [familyId, line.shown]))
  listeners.forEach(listener => listener())
}
const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

// Closing or reloading the tab is the one way left to lose a save: the browser asks first.
const warnOnLeave = (event: BeforeUnloadEvent) => event.preventDefault()

const flush = async (transport: Transport, queryClient: QueryClient, familyId: string) => {
  const line = saving.get(familyId)
  if (!line) return
  try {
    for (let order = line.queued; order; order = line.queued) {
      const notes = line.notes
      line.queued = undefined
      line.notes = []
      await callUnaryMethod(
        transport,
        setSelfServeLadder,
        { productFamilyLocalId: familyId, planIds: order, expected: { planIds: line.expected } },
        { headers: line.context ? { 'x-md-context': line.context } : undefined }
      )
      line.expected = order
      if (!line.queued) await invalidateLadder(queryClient)
      notes.forEach(note => toast.success(note))
    }
  } catch (error) {
    if (error instanceof ConnectError && error.code === Code.Aborted) {
      await invalidateLadder(queryClient)
      toast.error(LADDER_CHANGED)
    } else {
      toast.error(
        (error instanceof ConnectError && error.rawMessage) ||
          'The pricing page order could not be saved'
      )
    }
  } finally {
    saving.delete(familyId)
    if (saving.size === 0) window.removeEventListener('beforeunload', warnOnLeave)
    publish()
  }
}

/**
 * Saves product lines' ladders whole, each from the ladder it was changed from: a ladder changed
 * meanwhile elsewhere is reloaded, not overwritten. `pending` holds the orders being saved, by
 * product line, to show before the server confirms them.
 */
export const useSaveLadder = () => {
  const transport = useTransport()
  const queryClient = useQueryClient()
  const { organizationSlug, tenantSlug } = useParams()
  const pending = useSyncExternalStore(subscribe, () => shown)

  /** `from` is the ladder on screen when it was changed to `order`; `done` says it once saved. */
  const save = useCallback(
    (familyId: string, order: string[], from: string[], done?: string) => {
      const line = saving.get(familyId)
      if (line) {
        // One save in flight per line: moves made meanwhile collapse into the latest order.
        line.queued = order
        line.shown = order
        if (done) line.notes.push(done)
        publish()
        return
      }
      if (saving.size === 0) window.addEventListener('beforeunload', warnOnLeave)
      saving.set(familyId, {
        context: organizationSlug && `${organizationSlug}/${tenantSlug ?? ''}`,
        expected: from,
        shown: order,
        queued: order,
        notes: done ? [done] : [],
      })
      publish()
      void flush(transport, queryClient, familyId)
    },
    [transport, queryClient, organizationSlug, tenantSlug]
  )

  return { pending, save }
}
