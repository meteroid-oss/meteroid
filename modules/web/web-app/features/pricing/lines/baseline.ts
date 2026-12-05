import type { PhaseBaseline } from '@/edition/types'
import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { PriceComponentsState } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { Dispatch, SetStateAction } from 'react'

/** What a subscription or quote bills from the start, for the phases after it to build on. */
export const phaseBaseline = (
  planComponents: PriceComponent[],
  pricing: PriceComponentsState,
  addOns: AddOnSelection[],
  availableAddOns: AddOn[],
  setPricing?: Dispatch<SetStateAction<PriceComponentsState>>,
  discounts?: Record<string, string>
): PhaseBaseline => ({ planComponents, pricing, addOns, availableAddOns, setPricing, discounts })
