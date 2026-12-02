import { hasSlot, slotItems } from '@/edition'

import type { CustomerSegment } from '@/edition/types'

const useNoSegments = (): CustomerSegment[] => []

/** The saved segments a module provides; none without one. */
export const useCustomerSegments = (): CustomerSegment[] =>
  (slotItems('customers.segments')[0]?.useSegments ?? useNoSegments)()

export const segmentsAvailable = () => hasSlot('customers.segments')
