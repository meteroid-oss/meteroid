import type { UnratedKey, UnratedMetricUsage, Wallet } from '@/rpc/api/wallets/v1/models_pb'

/** The metrics a live balance leaves out for want of a rate. A balance still updating says
 * nothing yet: its list may be out of date too. */
export const unratedUsage = (wallets: Wallet[]): UnratedMetricUsage[] => {
  const byId = new Map<string, UnratedMetricUsage>()
  for (const wallet of wallets) {
    if (!wallet.live || wallet.live.stale) continue
    for (const metric of wallet.live.unratedUsage) byId.set(metric.id, metric)
  }
  return [...byId.values()]
}

/** "ap · no tier": a key's values in the card's order. */
export const unratedKeyLabel = (key: UnratedKey): string =>
  key.values.map(entry => entry.value ?? `no ${entry.dimension}`).join(' · ')

export const unratedUsageTitle = (metrics: UnratedMetricUsage[]): string =>
  metrics.length > 1
    ? `Unpriced usage not counted · ${metrics.length} metrics`
    : 'Unpriced usage not counted'
