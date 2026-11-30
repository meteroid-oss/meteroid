import { cn } from '@md/ui'

import { creditsLeftLabel, isCreditDepleted } from '@/features/entitlements/model'
import { useCreditUnit } from '@/features/entitlements/useCreditUnit'

import type { Feature } from '@/rpc/api/entitlements/v1/models_pb'

/** "600 Email credits left", in the warning tone once nothing is left. */
export const CreditsLeft = ({
  feature,
  remaining,
  className,
}: {
  feature: Feature | undefined
  remaining: string
  className?: string
}) => {
  const unit = useCreditUnit(feature)
  return (
    <span className={cn('tabular-nums', isCreditDepleted(remaining) && 'text-warning', className)}>
      {creditsLeftLabel(remaining, unit)}
    </span>
  )
}
