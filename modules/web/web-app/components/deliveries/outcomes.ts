/** Deliveries by outcome, as the stats endpoints count them. */
export interface DeliveryOutcomes {
  succeeded: number
  failed: number
  retrying: number
  cancelled: number
}

export const outcomesOf = (stats: {
  succeeded: bigint
  failed: bigint
  retrying: bigint
  cancelled: bigint
}): DeliveryOutcomes => ({
  succeeded: Number(stats.succeeded),
  failed: Number(stats.failed),
  retrying: Number(stats.retrying),
  cancelled: Number(stats.cancelled),
})

export const outcomesTotal = (o: DeliveryOutcomes) =>
  o.succeeded + o.failed + o.retrying + o.cancelled

/** Share of deliveries that went through. One still being retried has not, yet. */
export const successRate = (outcomes: DeliveryOutcomes): string | undefined => {
  const total = outcomesTotal(outcomes)
  if (total === 0) return undefined
  const rate = (outcomes.succeeded / total) * 100
  return `${rate >= 99.95 ? '100' : rate.toFixed(1)}%`
}
