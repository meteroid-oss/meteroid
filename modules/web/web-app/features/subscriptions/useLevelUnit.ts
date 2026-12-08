import { metricUnitFromProto } from '@/features/billing/metrics/units'
import { useComponentMetric } from '@/features/plans/pricecomponents/componentRefs'

import type { LevelUnit } from '@/features/subscriptions/capacityLevels'
import type { SubscriptionFee } from '@/rpc/api/subscriptions/v1/models_pb'

/** How a usage-levels charge's sizes read: its metric's unit, or money when it counts money. */
export const useLevelUnit = (fee: SubscriptionFee | undefined): LevelUnit => {
  const metricId = fee?.fee.case === 'capacity' ? fee.fee.value.metricId : undefined
  const metric = useComponentMetric(metricId)
  return { money: !!metric?.countsMoney, plural: metricUnitFromProto(metric)?.plural }
}
