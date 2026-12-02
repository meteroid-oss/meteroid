import { keepPreviousData } from '@tanstack/react-query'

import { useQueryState } from '@/hooks/useQueryState'
import { useQuery } from '@/lib/connectrpc'
import { HomeRange } from '@/rpc/api/stats/v1/home_pb'
import { homeFigures } from '@/rpc/api/stats/v1/stats-StatsService_connectquery'

export const HOME_RANGES = ['7d', '30d', '90d', '12m'] as const
export type HomeRangeKey = (typeof HOME_RANGES)[number]

const DEFAULT_RANGE: HomeRangeKey = '30d'

export const HOME_RANGE_PROTO: Record<HomeRangeKey, HomeRange> = {
  '7d': HomeRange.HOME_RANGE_7D,
  '30d': HomeRange.HOME_RANGE_30D,
  '90d': HomeRange.HOME_RANGE_90D,
  '12m': HomeRange.HOME_RANGE_12M,
}

/** The range as a length: "previous 30 days", "last 12 months". */
export const RANGE_PERIOD: Record<HomeRangeKey, string> = {
  '7d': '7 days',
  '30d': '30 days',
  '90d': '90 days',
  '12m': '12 months',
}

const rangeSerde = {
  serialize: (value: HomeRangeKey) => value,
  deserialize: (value: string): HomeRangeKey =>
    (HOME_RANGES as readonly string[]).includes(value) ? (value as HomeRangeKey) : DEFAULT_RANGE,
}

/** The range of the figures, the chart and the biggest moves, kept as `?range=`. */
export const useHomeRange = () =>
  useQueryState<HomeRangeKey>('range', DEFAULT_RANGE, { ...rangeSerde, replace: true })

export const useHomeFigures = (range: HomeRangeKey) =>
  useQuery(homeFigures, { range: HOME_RANGE_PROTO[range] }, { placeholderData: keepPreviousData })
