import type { Row } from './rateTable'
import type { RateCardLines } from './service'

/** A card with more rows than this opens on a line per value of its first dimension. */
export const LINED_FROM_ROWS = 200
/** Each group's lines shown at first, and how many more each "Show more" adds. */
export const LINES_SHOWN = 8
export const LINES_MORE = 50
/** A search leaving this few lines opens them. */
export const LINES_OPENED_BY_SEARCH = 3

/**
 * Whether a line is one `lowered` (a lowercase search) finds: the server found rows of it, or its
 * value or group holds the search.
 */
export const lineMatches = (
  value: string,
  lowered: string,
  found: ReadonlyMap<string, unknown>,
  group: string | undefined
) =>
  !lowered ||
  found.has(value) ||
  value.toLowerCase().includes(lowered) ||
  (group ?? '').toLowerCase().includes(lowered)

/**
 * Each dimension's patterns of the card's rows that are not `loaded`: the server counts every
 * row's patterns, the loaded rows' own are taken off. Linear in the rows and patterns.
 */
export function patternsElsewhere(patterns: RateCardLines['patterns'], loaded: Row[]): string[][] {
  return patterns.map((dimension, i) => {
    const left = new Map(dimension.patterns.map(({ pattern, rows }) => [pattern, rows]))
    for (const row of loaded) {
      // Added rows, and the Anything else row the sheet shows unrated, the server never counted.
      if (row.added || Object.keys(row.cells).length === 0) continue
      const pattern = row.key[i] ?? '*'
      left.set(pattern, (left.get(pattern) ?? 0) - 1)
    }
    return [...left].filter(([, rows]) => rows > 0).map(([pattern]) => pattern)
  })
}
