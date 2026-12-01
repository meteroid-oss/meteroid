import { entitlementCodes, useGate } from '@/hooks/useEntitlement'

import type { V2Presence } from '@/features/quotes/editor/quoteV2'
import type { GateState } from '@/hooks/useEntitlement'

/** Each v2 control shows when the tenant has it, or when the quote already uses it. */
export const useQuoteV2Gates = (present: V2Presence) => {
  const full = useGate(entitlementCodes.CPQ)
  const gate = (used: boolean): GateState => (used ? 'open' : full)

  return {
    lineEditing: gate(present.lineEditing),
    verified: gate(present.verified),
    countersigners: gate(present.countersigners),
    hubspot: gate(present.hubspot),
    customerActions: gate(present.customerActions),
  }
}
