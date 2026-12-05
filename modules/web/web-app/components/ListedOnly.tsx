import { Outlet } from 'react-router'

import { NotFound } from '@/features/NotFound'
import { useFeaturesQuery, useListed } from '@/hooks/useEntitlement'

/** Routes behind a gate: missing, as without their module, while the gate is hidden. */
export const ListedOnly = ({ gate }: { gate: string }) => {
  const { isLoading } = useFeaturesQuery()
  const listed = useListed(gate, { upsell: true })
  if (isLoading) return null
  return listed ? <Outlet /> : <NotFound />
}
