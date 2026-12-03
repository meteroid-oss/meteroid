import type { PhaseBaseline } from '@/edition/types'
import type { PriceComponentsState } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'

/** What a subscription or quote bills from the start, for the phases after it to build on. */
export const phaseBaseline = (
  pricing: PriceComponentsState,
  addOns: { addOnId: string; quantity?: number }[]
): PhaseBaseline => ({
  removed: pricing.components.removed,
  overridden: pricing.components.overridden.map(o => ({
    componentId: o.componentId,
    feeType: o.feeType,
    formData: o.formData,
  })),
  seats: Object.fromEntries(
    pricing.components.parameterized.flatMap(p =>
      p.initialSlotCount !== undefined ? [[p.componentId, p.initialSlotCount]] : []
    )
  ),
  addOns: addOns.map(a => ({ addOnId: a.addOnId, quantity: a.quantity ?? 1 })),
  extras: pricing.components.extra.map(e => e.name),
})
