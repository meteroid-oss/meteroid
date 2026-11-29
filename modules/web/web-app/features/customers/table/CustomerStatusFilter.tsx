import { optionField } from '@/features/filters/FilterBar'
import { LIFECYCLE_BUCKETS, lifecycleStateLabel } from '@/lib/lifecycle'

/** Archived scope, orthogonal to lifecycle. Maps to the list request `archived`
 * field: active -> false, archived -> true, all -> undefined. */
export type ArchivedScope = 'active' | 'archived' | 'all'

/** The customer list's Lifecycle filter, by bucket. */
export const LIFECYCLE_FIELD = optionField(
  'lifecycle',
  'Lifecycle',
  LIFECYCLE_BUCKETS.flatMap(bucket =>
    bucket.states.map(state => ({
      value: state,
      label: lifecycleStateLabel(state),
      group: bucket.label,
    }))
  )
)
