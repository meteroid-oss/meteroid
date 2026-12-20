import type { Row } from './rateTable'
import type {
  RateCardLineNote,
  RateCardRowFilter,
  RateCardRowNote,
  RateCardRowTone,
  RateCardRows,
} from '@/edition/types'
import type { ReactNode } from 'react'

/** The notes of every module on one row. */
export interface RowNote {
  badges: NonNullable<RateCardRowNote['badge']>[]
  asides: ReactNode[]
  cells: Record<string, ReactNode[]>
  group?: string
  actions: NonNullable<RateCardRowNote['actions']>
}

/** The notes of every module on a large card's line. */
export interface LineNote {
  group?: string
  badges: NonNullable<RateCardLineNote['badge']>[]
}

export interface RowNotes {
  note: (key: string[]) => RowNote | undefined
  line: (value: string) => LineNote | undefined
  valueName: (dimension: string, value: string) => string | undefined
  valueRank: (dimension: string, value: string) => number | undefined
  groups: string[]
  filters: RateCardRowFilter[]
}

/** The modules' annotations as one: each row's notes, their groups' order and the filters. */
export function mergeRowNotes(sources: (RateCardRows | undefined)[]): RowNotes {
  const given = sources.filter((source): source is RateCardRows => source !== undefined)
  return {
    note: key => {
      const notes = given.flatMap(source => {
        const note = source.note(key)
        return note ? [note] : []
      })
      if (notes.length === 0) return undefined
      const cells: Record<string, ReactNode[]> = {}
      for (const note of notes)
        for (const [column, node] of Object.entries(note.cells ?? {}))
          if (node !== undefined && node !== null) (cells[column] ??= []).push(node)
      return {
        badges: notes.flatMap(note => (note.badge ? [note.badge] : [])),
        asides: notes.flatMap(note =>
          note.aside === undefined || note.aside === null ? [] : [note.aside]
        ),
        cells,
        group: notes.find(note => note.group)?.group,
        actions: notes.flatMap(note => note.actions ?? []),
      }
    },
    line: value => {
      const notes = given.flatMap(source => {
        const note = source.line?.(value)
        return note ? [note] : []
      })
      if (notes.length === 0) return undefined
      return {
        group: notes.find(note => note.group)?.group,
        badges: notes.flatMap(note => (note.badge ? [note.badge] : [])),
      }
    },
    valueName: (dimension, value) =>
      given.map(source => source.valueName?.(dimension, value)).find(name => name !== undefined),
    valueRank: (dimension, value) =>
      given.map(source => source.valueRank?.(dimension, value)).find(rank => rank !== undefined),
    groups: given.flatMap(source => source.groups ?? []),
    filters: given.flatMap(source => source.filters ?? []),
  }
}

export const BADGE_VARIANTS: Record<
  RateCardRowTone,
  'secondary' | 'info' | 'warning' | 'destructive' | 'ghost'
> = {
  neutral: 'secondary',
  info: 'info',
  warning: 'warning',
  destructive: 'destructive',
  muted: 'ghost',
}

export interface RowQuery {
  search: string
  /** The values chosen of each filter, by its id; none chosen: the filter is off. */
  chosen: Record<string, string[]>
}

export const isNarrowed = (query: RowQuery) =>
  query.search.trim() !== '' || Object.values(query.chosen).some(values => values.length > 0)

/**
 * The rows the search and filters leave, a row in the draft always (an edit never hides). The
 * search matches a key's values, its label or its group, ignoring case.
 */
export function filterRows(
  rows: Row[],
  query: RowQuery,
  filters: RateCardRowFilter[],
  notes: (key: string[]) => RowNote | undefined,
  staged: (row: Row) => boolean
): Row[] {
  if (!isNarrowed(query)) return rows
  const search = query.search.trim().toLowerCase()
  const active = filters.filter(filter => (query.chosen[filter.id] ?? []).length > 0)
  return rows.filter(row => {
    if (staged(row)) return true
    if (row.anyOther || row.added) return false
    if (search) {
      const label = Object.values(row.cells).find(cell => cell.label)?.label ?? ''
      const texts = [...row.key, label, notes(row.key)?.group ?? '']
      if (!texts.some(text => text.toLowerCase().includes(search))) return false
    }
    return active.every(filter =>
      (query.chosen[filter.id] ?? []).some(value => filter.test(row.key, value))
    )
  })
}

export interface RowGroup {
  /** Unset: the rows follow the groups without a heading. */
  label?: string
  rows: Row[]
}

/**
 * The rows under the headings their notes name, in `order` then by name; rows of no group under
 * "Other". The draft's added rows and Anything else follow, without a heading.
 */
export function groupRows(
  rows: Row[],
  groupOf: (row: Row) => string | undefined,
  order: string[]
): RowGroup[] {
  const stored = rows.filter(row => !row.anyOther && !row.added)
  const tail = rows.filter(row => row.anyOther || row.added)
  if (!stored.some(row => groupOf(row) !== undefined)) return [{ rows }]
  const byGroup = new Map<string, Row[]>()
  const ungrouped: Row[] = []
  for (const row of stored) {
    const group = groupOf(row)
    if (group === undefined) ungrouped.push(row)
    else if (byGroup.has(group)) byGroup.get(group)?.push(row)
    else byGroup.set(group, [row])
  }
  const rank = (group: string) => {
    const at = order.indexOf(group)
    return at < 0 ? order.length : at
  }
  const groups: RowGroup[] = [...byGroup.keys()]
    .sort((a, b) => rank(a) - rank(b) || a.localeCompare(b))
    .map(label => ({ label, rows: byGroup.get(label) ?? [] }))
  if (ungrouped.length) groups.push({ label: 'Other', rows: ungrouped })
  if (tail.length) groups.push({ rows: tail })
  return groups
}

export interface LineGroup<T> {
  /** Unset: the lines are not grouped. */
  label?: string
  lines: T[]
}

/** Lines under the headings their notes name, in `order` then by name; lines of none under "Other". */
export function groupLines<T>(
  lines: T[],
  groupOf: (line: T) => string | undefined,
  order: string[]
): LineGroup<T>[] {
  if (!lines.some(line => groupOf(line) !== undefined)) return [{ lines }]
  const byGroup = new Map<string, T[]>()
  const ungrouped: T[] = []
  for (const line of lines) {
    const group = groupOf(line)
    if (group === undefined) ungrouped.push(line)
    else if (byGroup.has(group)) byGroup.get(group)?.push(line)
    else byGroup.set(group, [line])
  }
  const rank = (group: string) => {
    const at = order.indexOf(group)
    return at < 0 ? order.length : at
  }
  const groups: LineGroup<T>[] = [...byGroup.keys()]
    .sort((a, b) => rank(a) - rank(b) || a.localeCompare(b))
    .map(label => ({ label, lines: byGroup.get(label) ?? [] }))
  if (ungrouped.length) groups.push({ label: 'Other', lines: ungrouped })
  return groups
}
