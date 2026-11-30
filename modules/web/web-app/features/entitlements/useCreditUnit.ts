import { isCreditCounted } from '@/features/entitlements/model'
import { useCreditUnitNames } from '@/features/invoices/useCreditUnitNames'

import type { Feature } from '@/rpc/api/entitlements/v1/models_pb'

/** The credit unit a limit counts from, archived ones included; unset for any other feature. */
export const useCreditUnit = (feature: Feature | undefined) => {
  const unitId = isCreditCounted(feature) ? feature?.limit?.creditUnitId : undefined
  const units = useCreditUnitNames(!!unitId)
  return unitId ? units[unitId] : undefined
}
