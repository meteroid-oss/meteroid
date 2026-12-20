import { callUnaryMethod, createConnectQueryKey, useTransport } from '@connectrpc/connect-query'
import { keepPreviousData, skipToken } from '@tanstack/react-query'
import { useCallback } from 'react'

import { useMutation, useQuery } from '@/lib/connectrpc'
import {
  getRateCard,
  listRateCardChanges,
  listRateCardLines,
  setRateCardRates,
} from '@/rpc/api/ratecards/v1/ratecards-RateCardsService_connectquery'

import type { RateCard, RateCardEntry, RateCardLine } from '@/rpc/api/ratecards/v1/models_pb'
import type {
  ListRateCardLinesRequestSchema,
  ListRateCardLinesResponseSchema,
  RateCardChange,
  RateCardKeyRemovalSchema,
  RateCardRateInputSchema,
} from '@/rpc/api/ratecards/v1/ratecards_pb'
import type {
  DescMessage,
  DescMethodUnary,
  MessageInitShape,
  MessageShape,
} from '@bufbuild/protobuf'
import type { ConnectError } from '@connectrpc/connect'
import type { QueryKey } from '@tanstack/react-query'

export type RateCardRead = {
  card?: RateCard
  rates: RateCardEntry[]
  entries: RateCardEntry[]
  /** The one currency of a cost card. */
  currency?: string
}

export type RatesBatch = {
  rateCardId: string
  effectiveFrom?: string
  rates: MessageInitShape<typeof RateCardRateInputSchema>[]
  remove: MessageInitShape<typeof RateCardKeyRemovalSchema>[]
}

export type RatesSaved = { inserted: number; removed: number; replaced: number; unchanged: number }

export type ChangesPage = { changes: RateCardChange[]; nextCursor?: string }

/** A large card's rows as a line per value of its first dimension. */
export type RateCardLines = {
  lines: RateCardLine[]
  /** Every row of the card, searched or not. */
  totalRows: number
  /** Each dimension's patterns over every row, with how many rows use each. */
  patterns: { dimension: string; patterns: { pattern: string; rows: number }[] }[]
  currencies: string[]
}

type LinesMethod = DescMethodUnary<
  typeof ListRateCardLinesRequestSchema,
  typeof ListRateCardLinesResponseSchema
>

/** One request, not pages: the sheet groups every line, and there is one per model. */
export function useAllLines(method: LinesMethod, rateCardId: string, search: string) {
  const query = useQuery(
    method,
    { rateCardId, search: search || undefined },
    {
      placeholderData: keepPreviousData,
      select: (response): RateCardLines => ({
        lines: response.lines,
        totalRows: response.totalRows,
        patterns: response.patterns.map(dimension => ({
          dimension: dimension.dimension,
          patterns: dimension.patterns.map(({ pattern, rows }) => ({ pattern, rows })),
        })),
        currencies: response.currencies,
      }),
    }
  )
  return { data: query.data, isLoading: query.isLoading, refetch: query.refetch }
}

/** A whole card read on demand, e.g. to export it. */
export function useLoadWith<I extends DescMessage, O extends DescMessage>(
  method: DescMethodUnary<I, O>,
  input: (id: string) => MessageInitShape<I>,
  read: (response: MessageShape<O>) => RateCardRead
) {
  const transport = useTransport()
  return useCallback(
    async (id: string) => read(await callUnaryMethod(transport, method, input(id))),
    [transport, method, input, read]
  )
}

/**
 * The reads and writes a card's sheet makes. Core's rate cards by default; a module serving its
 * own cards (the Enterprise cost cards) passes its RPCs.
 */
export type RateCardService = {
  /** A price card bills usage; a cost card is in one currency, its columns are those it holds. */
  purpose: 'price' | 'cost'
  /**
   * The card and the rows whose first dimension is one of `firstValues` (every row when empty);
   * nothing while unset.
   */
  useCard: (
    id: string,
    firstValues: string[] | undefined
  ) => {
    data?: RateCardRead
    isLoading: boolean
    /** The rows shown are of the first values asked before, the ones asked still loading. */
    isPlaceholderData: boolean
    refetch: () => unknown
  }
  /** The card's lines, those holding `search` when given. */
  useLines: (
    id: string,
    search: string
  ) => { data?: RateCardLines; isLoading: boolean; refetch: () => unknown }
  /** Reads the whole card, every row. */
  useLoadCard: () => (id: string) => Promise<RateCardRead>
  useSetRates: (options: {
    onSuccess: (saved: RatesSaved) => void
    onError: (error: ConnectError) => void
  }) => { mutate: (batch: RatesBatch) => void; isPending: boolean }
  useChanges: (input: { rateCardId: string; cursor?: string; limit: number }) => {
    data?: ChangesPage
    isLoading: boolean
    isFetching: boolean
  }
  changesKey: QueryKey
}

export const coreRateCards: RateCardService = {
  purpose: 'price',
  useCard: (id, firstValues) =>
    useQuery(getRateCard, firstValues ? { id, firstValues } : skipToken, {
      placeholderData: keepPreviousData,
    }),
  useLines: (id, search) => useAllLines(listRateCardLines, id, search),
  useLoadCard: () => useLoadWith(getRateCard, cardInput, readCard),
  useSetRates: options => useMutation(setRateCardRates, options),
  useChanges: input => useQuery(listRateCardChanges, input),
  changesKey: createConnectQueryKey({ schema: listRateCardChanges, cardinality: undefined }),
}

const cardInput = (id: string) => ({ id })
const readCard = (response: RateCardRead) => response
