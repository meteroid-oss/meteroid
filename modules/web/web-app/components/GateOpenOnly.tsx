import { Outlet } from 'react-router'

import { NotFound } from '@/features/NotFound'
import { useFeaturesQuery, useGate } from '@/hooks/useEntitlement'

/** Routes missing unless the gate is open; `fallback` is read while the code is unknown. */
export const GateOpenOnly = ({ gate, fallback = false }: { gate: string; fallback?: boolean }) => {
  const { isLoading } = useFeaturesQuery()
  const open = useGate(gate, { default: fallback }) === 'open'
  if (isLoading) return null
  return open ? <Outlet /> : <NotFound />
}
