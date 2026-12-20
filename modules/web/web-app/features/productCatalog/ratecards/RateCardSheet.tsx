import { createQueryOptions, skipToken, useMutation, useTransport } from '@connectrpc/connect-query'
import {
  Alert,
  AlertDescription,
  AlertTitle,
  Badge,
  Button,
  DatePicker,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  Spinner,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Textarea,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  cn,
} from '@md/ui'
import { useQueries, useQueryClient } from '@tanstack/react-query'
import { format } from 'date-fns'
import { ChevronRightIcon, MoreHorizontalIcon, PlusIcon } from 'lucide-react'
import { Fragment, useMemo, useState } from 'react'
import { toast } from 'sonner'

import { ListToolbarSearch } from '@/components/layouts/ListPageLayout'
import { Slot } from '@/edition'
import { FilterBar, optionField } from '@/features/filters/FilterBar'
import { useCreditUnit } from '@/features/pricing/CreditUnitPriceFields'
import { useDebounceValue } from '@/hooks/useDebounce'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { rpcErrorMessage } from '@/lib/rpcError'
import { downloadCsv } from '@/lib/utils/csv'
import { formatCurrencyNoRounding } from '@/lib/utils/numbers'
import { getBillableMetric } from '@/rpc/api/billablemetrics/v1/billablemetrics-BillableMetricsService_connectquery'
import { discoverPropertyValues } from '@/rpc/api/eventinsights/v1/eventinsights-EventInsightsService_connectquery'
import {
  RateCardUnmatched,
  type RateCard,
  type RateCardLine,
} from '@/rpc/api/ratecards/v1/models_pb'
import { updateRateCard } from '@/rpc/api/ratecards/v1/ratecards-RateCardsService_connectquery'
import { listTenantCurrencies } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

import { UNMATCHED_OPTIONS } from './NewRateCardDialog'
import { RateCardHistory } from './RateCardHistory'
import { shortDay } from './history'
import { parseRateLines, type RateLine } from './rateLines'
import {
  CREDITS,
  acceptRateInput,
  buildRows,
  changeOf,
  columnsOf,
  currencySymbol,
  dimensionName,
  draftRows,
  emptyDraft,
  exportLines,
  importLines,
  isMoney,
  listNames,
  newRowId,
  rateCardHeading,
  sameRate,
  unitOf,
  unitSizeLabel,
  unratedAfter,
  type Draft,
  type Row,
} from './rateTable'
import {
  LINED_FROM_ROWS,
  LINES_MORE,
  LINES_OPENED_BY_SEARCH,
  LINES_SHOWN,
  lineMatches,
  patternsElsewhere,
} from './rowLines'
import {
  BADGE_VARIANTS,
  filterRows,
  groupLines,
  groupRows,
  isNarrowed,
  type LineGroup,
  type RowQuery,
} from './rowNotes'
import { coreRateCards, type RateCardService } from './service'
import { useRowNotes } from './useRowNotes'

const isoDay = (date: Date) => format(date, 'yyyy-MM-dd')

export const unmatchedLabel = (card: RateCard) =>
  card.onUnmatched === RateCardUnmatched.IGNORE ? 'Left unbilled' : 'Holds the invoice'

/** What a price card's unmatched usage does, changed in place; held invoices are retried. */
const UnmatchedSelect = ({ card, onChanged }: { card: RateCard; onChanged: () => void }) => {
  const update = useMutation(updateRateCard, {
    onSuccess: () => {
      toast.success('Saved: held invoices are retried')
      onChanged()
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The rate card could not be saved')),
  })
  return (
    <Select
      value={card.onUnmatched === RateCardUnmatched.IGNORE ? 'ignore' : 'hold'}
      disabled={update.isPending}
      onValueChange={value =>
        update.mutate({
          id: card.id,
          onUnmatched: value === 'ignore' ? RateCardUnmatched.IGNORE : RateCardUnmatched.HOLD,
        })
      }
    >
      <SelectTrigger className="mt-1 h-7 w-[170px] text-xs">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {UNMATCHED_OPTIONS.map(option => (
          <SelectItem key={option.value} value={option.value}>
            {option.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}

/** The values seen of each dimension on the metric's events, most frequent first. */
function useSeenValues(eventCode: string | undefined, dimensions: string[]) {
  const transport = useTransport()
  const results = useQueries({
    queries: (eventCode ? dimensions : []).map(dimension =>
      createQueryOptions(
        discoverPropertyValues,
        { eventCode: eventCode ?? '', propertyKey: dimension, limit: 50 },
        { transport }
      )
    ),
  })
  return Object.fromEntries(
    dimensions.map((dimension, i) => [
      dimension,
      results[i]?.data?.values.map(v => v.value).filter(Boolean) ?? [],
    ])
  ) as Record<string, string[]>
}

/**
 * A card's rates as one table, a row per key and a column per currency (or its credit unit).
 * Edits are staged and saved as one batch, from today or a day picked. Its history shows each
 * row's rates over time and who changed them.
 */
export const RateCardSheet = ({
  id,
  onClose,
  service = coreRateCards,
}: {
  id: string
  onClose: () => void
  service?: RateCardService
}) => {
  const [today] = useState(() => isoDay(new Date()))
  const [query, setQuery] = useState<RowQuery>({ search: '', chosen: {} })
  // A large card's lines opened, those holding staged rates (kept loaded), and how many of each
  // group's lines are shown.
  const [opened, setOpened] = useState<string[]>([])
  const [kept, setKept] = useState<string[]>([])
  const [shownLines, setShownLines] = useState<Record<string, number>>({})
  const search = useDebounceValue(query.search.trim(), 300)
  const linesQuery = service.useLines(id, '')
  const totals = linesQuery.data
  // A large card opens on a line per value of its first dimension, its rows loaded once opened.
  const lined = !!totals && totals.patterns.length > 1 && totals.totalRows > LINED_FROM_ROWS
  const searchedQuery = service.useLines(id, lined ? search : '')
  const searchedLines = lined && search ? searchedQuery.data?.lines : undefined
  const openedBySearch =
    searchedLines && searchedLines.length <= LINES_OPENED_BY_SEARCH
      ? searchedLines.map(line => line.value)
      : []
  // The rows loaded: every one of a small card; of a large one, the lines open and `*`'s.
  const firstValues = !totals
    ? undefined
    : lined
      ? [...new Set(['*', ...opened, ...kept, ...openedBySearch])].sort()
      : []
  const cardQuery = service.useCard(id, firstValues)
  const loadCard = service.useLoadCard()
  const card = cardQuery.data?.card
  const metric = useQuery(getBillableMetric, card ? { id: card.metricId } : skipToken).data
    ?.billableMetric
  const tenantCurrencies = useQuery(listTenantCurrencies).data?.currencies
  const creditUnit = useCreditUnit(card?.creditUnitId)
  const canEdit = usePermissions().has('catalog:manage')
  const seen = useSeenValues(metric?.code, card?.dimensions ?? [])

  const [draft, setDraft] = useState<Draft>(emptyDraft)
  const [from, setFrom] = useState<Date | undefined>()
  const [importing, setImporting] = useState(false)
  const [view, setView] = useState<'rates' | 'history'>('rates')
  // The row whose history was asked for, to open the history on it.
  const [historyOf, setHistoryOf] = useState<string[]>()
  const queryClient = useQueryClient()
  // The cell whose last keystroke was refused, to say why it did nothing.
  const [refused, setRefused] = useState<string>()
  // The cell picked in an opened line's grid, of the currency shown.
  const [gridColumn, setGridColumn] = useState<string>()

  const rows = useMemo(
    () =>
      card
        ? buildRows(card, cardQuery.data?.rates ?? [], cardQuery.data?.entries ?? [], today)
        : [],
    [card, cardQuery.data, today]
  )
  const shown = draftRows(rows, draft)
  // A cost card is in one currency: its columns are those it holds rates in.
  const only =
    service.purpose === 'cost' ? (cardQuery.data?.currency ?? tenantCurrencies?.[0]) : undefined
  const columns = card
    ? columnsOf(card, tenantCurrencies ?? [], rows, draft, only, lined ? totals.currencies : [])
    : []
  const change = useMemo(() => changeOf(rows, draft), [rows, draft])
  const count = change.rates.length + change.remove.length
  const invalid = Object.keys(change.errors).length > 0
  const backdated = from !== undefined && isoDay(from) < today
  const staged = count > 0 || invalid || draft.added.length > 0 || draft.removed.length > 0
  const empty = !lined && !shown.some(row => row.added || Object.keys(row.cells).length > 0)

  const onRatesChanged = () => {
    cardQuery.refetch()
    linesQuery.refetch()
    queryClient.invalidateQueries({ queryKey: service.changesKey })
  }
  const notes = useRowNotes({
    cardId: id,
    purpose: service.purpose,
    card,
    rates: cardQuery.data?.rates ?? [],
    firstValues,
    onRatesChanged,
  })
  const noted = new Map<string, ReturnType<typeof notes.note>>()
  const noteOf = (key: string[]) => {
    const at = key.join('\u0001')
    if (!noted.has(at)) noted.set(at, notes.note(key))
    return noted.get(at)
  }
  const inDraft = (row: Row) =>
    !!row.added || draft.removed.includes(row.id) || draft.edits[row.id] !== undefined
  const keyed = rows.filter(row => !row.anyOther).length
  const narrowed = isNarrowed(query)
  const visible = filterRows(shown, query, notes.filters, noteOf, inDraft)
  const matched = visible.filter(row => !row.anyOther && !row.added).length
  const groups = lined ? [] : groupRows(visible, row => noteOf(row.key)?.group, notes.groups)
  const width = (card?.dimensions.length ?? 0) + columns.length + 1

  // A large card's lines: those the search (by row on the server, by line or group here) and the
  // filters leave, a line holding staged rates always.
  const searchedBy = new Map((searchedLines ?? []).map(line => [line.value, line]))
  const lowered = search.toLowerCase()
  const lineFilters = notes.filters.filter(
    filter => filter.testLine && (query.chosen[filter.id] ?? []).length > 0
  )
  const lineShown = (line: RateCardLine) =>
    line.value !== '*' &&
    (kept.includes(line.value) ||
      (lineMatches(line.value, lowered, searchedBy, notes.line(line.value)?.group) &&
        lineFilters.every(filter =>
          (query.chosen[filter.id] ?? []).some(value => filter.testLine?.(line.value, value))
        )))
  const lineList = lined ? totals.lines.filter(line => line.value !== '*') : []
  const visibleLines = lineList.filter(lineShown).map(line => searchedBy.get(line.value) ?? line)
  const lineGroups = groupLines(visibleLines, line => notes.line(line.value)?.group, notes.groups)
  // The rows loaded of each line, and those the search and filters leave.
  const loadedOf = new Map<string, Row[]>()
  const visibleOf = new Map<string, Row[]>()
  for (const [byValue, from] of [
    [loadedOf, shown],
    [visibleOf, visible],
  ] as const)
    for (const row of from) {
      if (row.anyOther || row.added || row.key[0] === '*') continue
      const value = row.key[0]
      if (byValue.has(value)) byValue.get(value)?.push(row)
      else byValue.set(value, [row])
    }
  // Rows outside the lines: `*` models, Anything else and the rows added.
  const tailRows = lined
    ? visible.filter(row => row.anyOther || row.added || row.key[0] === '*')
    : []
  const localFilters = notes.filters.map(filter => ({
    field: optionField(filter.id, filter.label, filter.options, {
      multi: filter.options.length > 1,
    }),
    values: query.chosen[filter.id] ?? [],
    set: (values: string[]) =>
      setQuery(q => ({ ...q, chosen: { ...q.chosen, [filter.id]: values } })),
  }))

  const save = service.useSetRates({
    onSuccess: result => {
      const done = [
        result.inserted && `${result.inserted} set`,
        result.removed && `${result.removed} removed`,
        result.replaced && `${result.replaced} scheduled replaced`,
      ].filter(Boolean)
      toast.success(done.length ? `Rates saved: ${done.join(', ')}` : 'Nothing changed')
      setDraft(emptyDraft)
      setFrom(undefined)
      setKept([])
      onRatesChanged()
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The rates could not be saved')),
  })

  // A large card's line holding a staged rate stays loaded, or its edit would be lost.
  const keep = (row: Row) => {
    const value = row.key[0]
    if (lined && !row.added && value !== undefined && !kept.includes(value))
      setKept(values => [...values, value])
  }
  const edit = (row: Row, column: string, text: string) => {
    const accepted = acceptRateInput(text)
    setRefused(accepted === undefined ? `${row.id}/${column}` : undefined)
    if (accepted === undefined) return
    keep(row)
    setDraft(d => ({
      ...d,
      edits: { ...d.edits, [row.id]: { ...d.edits[row.id], [column]: accepted } },
    }))
  }
  const setKey = (rowId: string, index: number, pattern: string) =>
    setDraft(d => ({
      ...d,
      added: d.added.map(a =>
        a.id === rowId ? { ...a, key: a.key.map((p, i) => (i === index ? pattern : p)) } : a
      ),
    }))
  const addRow = () => {
    if (!card) return
    setDraft(d => ({
      ...d,
      added: [...d.added, { id: newRowId(), key: card.dimensions.map(() => '') }],
    }))
  }
  const remove = (row: Row) => {
    keep(row)
    setDraft(d => {
      if (!row.added) return { ...d, removed: [...d.removed, row.id] }
      const edits = { ...d.edits }
      delete edits[row.id]
      return { ...d, edits, added: d.added.filter(a => a.id !== row.id) }
    })
  }
  const restore = (row: Row) =>
    setDraft(d => ({ ...d, removed: d.removed.filter(r => r !== row.id) }))
  const showHistory = (key?: string[]) => {
    setHistoryOf(key)
    setView('history')
  }

  // Every row of the card: a large card's are read for it.
  const allRows = async () => {
    if (!card || !lined) return rows
    const whole = await loadCard(id)
    return buildRows(card, whole.rates, whole.entries, today)
  }
  const exportCsv = async () => {
    if (!card) return
    try {
      const header = [...card.dimensions, ...(isMoney(card) ? ['currency'] : []), 'rate']
      downloadCsv(`${card.code}-rates.csv`, header, exportLines(card, await allRows()))
    } catch (error) {
      toast.error(rpcErrorMessage(error, 'The rates could not be read'))
    }
  }
  const stageImport = async (lines: RateLine[]) => {
    try {
      const every = await allRows()
      if (lined)
        setKept(values => [...new Set([...values, ...lines.flatMap(line => line.key[0] ?? [])])])
      setDraft(d => importLines(every, d, lines))
      setImporting(false)
      toast.success(`${lines.length} rates staged: save to apply them`)
    } catch (error) {
      toast.error(rpcErrorMessage(error, 'The rates could not be read'))
    }
  }

  const creditName = creditUnit?.pluralName || creditUnit?.name
  const per = card ? unitSizeLabel(card.unitSize, unitOf(metric?.unitLabel)) : ''
  const columnLabel = (column: string) => (column === CREDITS ? creditName || 'Credits' : column)
  const amount = (rate: string, column: string) =>
    column === CREDITS ? rate : formatCurrencyNoRounding(rate, column)
  const sample = (dimension: string) => seen[dimension]?.[0]

  const emptyText = () => {
    if (!card) return ''
    const each = `No rates yet. Add a row for each ${listNames(card.dimensions.map(dimensionName))}`
    if (!card.dimensions.some(sample)) return `${each} with its rate ${per}.`
    const key = card.dimensions.map(d => sample(d) ?? 'any').join(' · ')
    const rate =
      columns[0] && columns[0] !== CREDITS
        ? formatCurrencyNoRounding('2.5', columns[0])
        : `2.50${creditName ? ` ${creditName}` : ''}`
    return `${each}, e.g. ${key} → ${rate} ${per}.`
  }

  // Seen values left unrated always warn; a card merely without Anything else, while saving.
  const unratedCheck =
    card && service.purpose === 'price' && card.onUnmatched !== RateCardUnmatched.IGNORE
      ? unratedAfter(
          rows,
          draft,
          card.dimensions,
          seen,
          lined ? patternsElsewhere(totals.patterns, rows) : []
        )
      : undefined
  const unrated =
    unratedCheck && (unratedCheck.values.length > 0 || staged) ? unratedCheck : undefined

  const unmatchedHint =
    card?.onUnmatched === RateCardUnmatched.IGNORE
      ? 'Leave it empty to leave that usage unbilled.'
      : 'Leave it empty to hold the invoice until you price it.'

  /** A row's menu: its history, the modules' actions, removing or restoring it. */
  const rowMenu = (row: Row, trigger = 'h-8 w-8') => {
    const removed = draft.removed.includes(row.id)
    // A stored row with rates has a history; one added in the draft none.
    const rated = !row.added && Object.keys(row.cells).length > 0
    const actions = removed || row.added ? [] : (noteOf(row.key)?.actions ?? [])
    if (!rated && actions.length === 0 && !(canEdit && (removed || row.added))) return null
    return (
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="ghost" size="icon" className={trigger} aria-label="Row actions">
            <MoreHorizontalIcon className="h-4 w-4" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          {rated && (
            <DropdownMenuItem onClick={() => showHistory(row.key)}>History</DropdownMenuItem>
          )}
          {actions.map(action => (
            <DropdownMenuItem
              key={action.label}
              disabled={action.disabled}
              onClick={action.onSelect}
            >
              {action.label}
            </DropdownMenuItem>
          ))}
          {canEdit && actions.length > 0 && <DropdownMenuSeparator />}
          {canEdit &&
            (removed ? (
              <DropdownMenuItem onClick={() => restore(row)}>Restore</DropdownMenuItem>
            ) : (
              <DropdownMenuItem onClick={() => remove(row)}>Remove</DropdownMenuItem>
            ))}
        </DropdownMenuContent>
      </DropdownMenu>
    )
  }

  const renderRow = (row: Row, inLine = false) => {
    if (!card) return null
    const removed = draft.removed.includes(row.id)
    const label = Object.values(row.cells).find(c => c.label)?.label
    const note = row.added ? undefined : noteOf(row.key)
    const badges = note?.badges.map(badge => {
      const shown = (
        <Badge variant={BADGE_VARIANTS[badge.tone]} size="sm">
          {badge.label}
        </Badge>
      )
      return (
        <span key={badge.label} className="ml-2 inline-flex align-middle">
          {badge.tooltip ? (
            <Tooltip>
              <TooltipTrigger asChild>
                <span className="inline-flex">{shown}</span>
              </TooltipTrigger>
              <TooltipContent>{badge.tooltip}</TooltipContent>
            </Tooltip>
          ) : (
            shown
          )}
        </span>
      )
    })
    const asides = note?.asides.map((aside, i) => (
      <div key={i} className="text-[11px] text-muted-foreground">
        {aside}
      </div>
    ))
    return (
      <TableRow
        key={row.id}
        className={cn(removed && 'opacity-50', row.anyOther && 'border-t-2 bg-muted/30')}
      >
        {row.anyOther ? (
          <TableCell colSpan={card.dimensions.length} className="align-top">
            <span className={cn('font-medium', removed && 'line-through')}>Anything else</span>
            {badges}
            <p className="text-[11px] text-muted-foreground">
              Usage no row above matches. {unmatchedHint}
            </p>
            {service.purpose === 'price' && canEdit && !removed && (
              <UnmatchedSelect card={card} onChanged={() => cardQuery.refetch()} />
            )}
            {asides}
          </TableCell>
        ) : row.added ? (
          card.dimensions.map((dimension, i) => (
            <TableCell key={dimension} className="align-top">
              <Input
                className="h-8 font-mono"
                placeholder={`any${sample(dimension) ? ` (e.g. ${sample(dimension)})` : ''}`}
                list={`rate-card-values-${dimension}`}
                value={row.key[i]}
                onChange={event => setKey(row.id, i, event.target.value)}
                autoFocus={i === 0}
              />
              {i === 0 && change.errors[row.id] && (
                <p className="mt-1 text-[11px] text-destructive">{change.errors[row.id]}</p>
              )}
            </TableCell>
          ))
        ) : (
          row.key.map((pattern, i) => (
            <TableCell key={i} className={cn('align-top', inLine && i === 0 && 'pl-9')}>
              {inLine && i === 0 ? null : pattern === '*' ? (
                <span className={cn('text-muted-foreground', removed && 'line-through')}>any</span>
              ) : (
                <span className={cn('font-mono', removed && 'line-through')}>{pattern}</span>
              )}
              {i === 0 && badges}
              {i === 0 && label && <p className="text-[11px] text-muted-foreground">{label}</p>}
              {i === 0 && asides}
            </TableCell>
          ))
        )}
        {columns.map(column => {
          const cellId = `${row.id}/${column}`
          const cell = row.cells[column]
          const typed = draft.edits[row.id]?.[column]
          const value = typed ?? cell?.rate ?? ''
          const changed = typed !== undefined && !sameRate(typed.trim() || undefined, cell?.rate)
          const error = refused === cellId ? 'Not a number' : change.errors[cellId]
          const symbol = column === CREDITS ? '' : currencySymbol(column)
          return (
            <TableCell key={column} className="align-top">
              <div className="relative ml-auto w-32">
                {symbol && (
                  <span className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-xs text-muted-foreground">
                    {symbol}
                  </span>
                )}
                <Input
                  type="text"
                  inputMode="decimal"
                  aria-label={`${columnLabel(column)} ${per}`}
                  className={cn(
                    'h-8 text-right font-mono tabular-nums',
                    symbol && (symbol.length > 1 ? 'pl-10' : 'pl-6'),
                    changed && 'border-primary',
                    error && 'border-destructive'
                  )}
                  placeholder="—"
                  value={value}
                  disabled={!canEdit || removed}
                  onChange={event => edit(row, column, event.target.value)}
                  onBlur={() => refused === cellId && setRefused(undefined)}
                />
              </div>
              {error && <p className="mt-1 text-right text-[11px] text-destructive">{error}</p>}
              {cell?.scheduled.map(s => (
                <p key={s.from} className="mt-1 text-right text-[11px] text-muted-foreground">
                  → {s.rate === undefined ? 'removed' : amount(s.rate, column)} from{' '}
                  {shortDay(s.from)}
                </p>
              ))}
              {note?.cells[column]?.map((aside, i) => (
                <div key={i} className="mt-1 text-right text-[11px] text-muted-foreground">
                  {aside}
                </div>
              ))}
            </TableCell>
          )
        })}
        <TableCell className="align-top">{rowMenu(row)}</TableCell>
      </TableRow>
    )
  }

  const lineNoun = (count: number) => {
    const name = card ? dimensionName(card.dimensions[0]).toLowerCase() : ''
    return count === 1 ? name : `${name}s`
  }
  const range = (line: RateCardLine, column: string) => {
    const at = line.ranges.find(range =>
      column === CREDITS ? range.currency === undefined : range.currency === column
    )
    if (!at) return '—'
    return at.low === at.high
      ? amount(at.low, column)
      : `${amount(at.low, column)} – ${amount(at.high, column)}`
  }
  const toggle = (value: string) =>
    setOpened(open => (open.includes(value) ? open.filter(v => v !== value) : [...open, value]))
  const valueText = (dimension: string, value: string) =>
    notes.valueName(dimension, value) ?? (value === '*' ? 'any' : value)
  // A dimension's values in the modules' order, then by name.
  const byRank = (dimension: string) => (a: string, b: string) => {
    const ra = notes.valueRank(dimension, a) ?? (a === '*' ? -1 : Number.MAX_SAFE_INTEGER)
    const rb = notes.valueRank(dimension, b) ?? (b === '*' ? -1 : Number.MAX_SAFE_INTEGER)
    return ra - rb || a.localeCompare(b)
  }

  /** An opened line as a grid: the middle dimensions as rows, the last one as columns. */
  const renderGrid = (rows: Row[]) => {
    if (!card) return null
    const column = gridColumn && columns.includes(gridColumn) ? gridColumn : columns[0]
    const middles = card.dimensions.slice(1, -1)
    const last = card.dimensions[card.dimensions.length - 1]
    const rowsOf = new Map<string, Map<string, Row>>()
    const tiers = new Set<string>()
    for (const row of rows) {
      const middle = row.key.slice(1, -1).join('\u0001')
      const tier = row.key[row.key.length - 1]
      tiers.add(tier)
      if (!rowsOf.has(middle)) rowsOf.set(middle, new Map())
      rowsOf.get(middle)?.set(tier, row)
    }
    const tierOrder = [...tiers].sort(byRank(last))
    const middleOrder = [...rowsOf.keys()].sort((a, b) => {
      const pa = a.split('\u0001')
      const pb = b.split('\u0001')
      for (const [i, dimension] of middles.entries()) {
        const order = byRank(dimension)(pa[i], pb[i])
        if (order) return order
      }
      return 0
    })
    const symbol = column === CREDITS ? '' : currencySymbol(column)
    return (
      <TableRow className="hover:bg-transparent">
        <TableCell colSpan={width} className="py-2 pl-9">
          <Table containerClassName="rounded-md border border-border">
            <TableHeader>
              <TableRow>
                <TableHead className="h-auto py-2">
                  <div>{middles.map(dimensionName).join(' · ')}</div>
                  {columns.length > 1 && (
                    <Select value={column} onValueChange={setGridColumn}>
                      <SelectTrigger className="mt-1 h-7 w-24 text-xs font-normal">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {columns.map(option => (
                          <SelectItem key={option} value={option}>
                            {columnLabel(option)}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  )}
                </TableHead>
                {tierOrder.map(tier => (
                  <TableHead key={tier} className="h-auto w-44 py-2 pr-11 text-right">
                    <div>{valueText(last, tier)}</div>
                    <div className="text-[11px] font-normal">{columnLabel(column)}</div>
                  </TableHead>
                ))}
              </TableRow>
            </TableHeader>
            <TableBody>
              {middleOrder.map(middle => {
                const byTier = rowsOf.get(middle) ?? new Map<string, Row>()
                const parts = middle.split('\u0001')
                return (
                  <TableRow key={middle}>
                    <TableCell className="align-top">
                      {middles.map((dimension, i) => valueText(dimension, parts[i])).join(' · ')}
                    </TableCell>
                    {tierOrder.map(tier => {
                      const row = byTier.get(tier)
                      if (!row)
                        return (
                          <TableCell
                            key={tier}
                            className="pr-11 text-right align-top text-muted-foreground"
                          >
                            —
                          </TableCell>
                        )
                      const cellId = `${row.id}/${column}`
                      const removed = draft.removed.includes(row.id)
                      const cell = row.cells[column]
                      const typed = draft.edits[row.id]?.[column]
                      const value = typed ?? cell?.rate ?? ''
                      const changed =
                        typed !== undefined && !sameRate(typed.trim() || undefined, cell?.rate)
                      const error = refused === cellId ? 'Not a number' : change.errors[cellId]
                      const note = noteOf(row.key)
                      const marked = note?.badges.filter(badge => badge.tone !== 'neutral') ?? []
                      const told = [...(note?.asides ?? []), ...(note?.cells[column] ?? [])]
                      const input = (
                        <div className="relative w-32">
                          {symbol && (
                            <span className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-xs text-muted-foreground">
                              {symbol}
                            </span>
                          )}
                          <Input
                            type="text"
                            inputMode="decimal"
                            aria-label={`${columnLabel(column)} ${per}`}
                            className={cn(
                              'h-8 text-right font-mono tabular-nums',
                              symbol && (symbol.length > 1 ? 'pl-10' : 'pl-6'),
                              changed && 'border-primary',
                              error && 'border-destructive',
                              removed && 'line-through'
                            )}
                            placeholder="—"
                            value={value}
                            disabled={!canEdit || removed}
                            onChange={event => edit(row, column, event.target.value)}
                            onBlur={() => refused === cellId && setRefused(undefined)}
                          />
                        </div>
                      )
                      return (
                        <TableCell key={tier} className={cn('align-top', removed && 'opacity-50')}>
                          <div className="group flex items-center justify-end gap-0.5">
                            {told.length > 0 ? (
                              <Tooltip>
                                <TooltipTrigger asChild>{input}</TooltipTrigger>
                                <TooltipContent>
                                  {told.map((line, i) => (
                                    <div key={i}>{line}</div>
                                  ))}
                                </TooltipContent>
                              </Tooltip>
                            ) : (
                              input
                            )}
                            <div className="w-6 opacity-0 transition-opacity focus-within:opacity-100 group-hover:opacity-100">
                              {rowMenu(row, 'h-6 w-6')}
                            </div>
                          </div>
                          {error && (
                            <p className="mt-1 text-right text-[11px] text-destructive">{error}</p>
                          )}
                          {cell?.scheduled.map(s => (
                            <p
                              key={s.from}
                              className="mt-1 pr-6 text-right text-[11px] text-muted-foreground"
                            >
                              → {s.rate === undefined ? 'removed' : amount(s.rate, column)} from{' '}
                              {shortDay(s.from)}
                            </p>
                          ))}
                          {marked.map(badge => (
                            <div key={badge.label} className="mt-1 pr-6 text-right">
                              <Badge variant={BADGE_VARIANTS[badge.tone]} size="sm">
                                {badge.label}
                              </Badge>
                            </div>
                          ))}
                        </TableCell>
                      )
                    })}
                  </TableRow>
                )
              })}
            </TableBody>
          </Table>
        </TableCell>
      </TableRow>
    )
  }

  /** A group's lines, the first ones shown, each line's rows loaded and drawn once opened. */
  const renderLines = (group: LineGroup<RateCardLine>) => {
    if (!card) return null
    const name = group.label ?? ''
    const limit = narrowed ? group.lines.length : (shownLines[name] ?? LINES_SHOWN)
    const rest = group.lines.length - limit
    return (
      <>
        {group.lines.slice(0, limit).map(line => {
          const open =
            opened.includes(line.value) ||
            kept.includes(line.value) ||
            openedBySearch.includes(line.value)
          const loaded = loadedOf.has(line.value)
          const rows = visibleOf.get(line.value) ?? []
          const badges = notes.line(line.value)?.badges ?? []
          return (
            <Fragment key={line.value}>
              <TableRow className="cursor-pointer" onClick={() => toggle(line.value)}>
                <TableCell colSpan={card.dimensions.length} className="align-top">
                  <button
                    type="button"
                    className="flex items-center gap-2 text-left"
                    aria-expanded={open}
                  >
                    <ChevronRightIcon
                      className={cn(
                        'h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform',
                        open && 'rotate-90'
                      )}
                    />
                    <span className="font-mono">{line.value}</span>
                    <span className="text-xs text-muted-foreground">
                      {line.rows} {line.rows === 1 ? 'rate' : 'rates'}
                    </span>
                    {badges.map(badge => (
                      <Badge key={badge.label} variant={BADGE_VARIANTS[badge.tone]} size="sm">
                        {badge.label}
                      </Badge>
                    ))}
                  </button>
                  {line.nextChange && (
                    <p className="ml-[22px] text-[11px] text-muted-foreground">
                      Changes from {shortDay(line.nextChange)}
                    </p>
                  )}
                </TableCell>
                {columns.map(column => (
                  <TableCell
                    key={column}
                    className="whitespace-nowrap text-right align-top font-mono text-xs tabular-nums text-muted-foreground"
                  >
                    {range(line, column)}
                  </TableCell>
                ))}
                <TableCell />
              </TableRow>
              {open &&
                (!loaded ? (
                  <TableRow className="hover:bg-transparent">
                    <TableCell colSpan={width} className="py-3 text-center">
                      <Spinner />
                    </TableCell>
                  </TableRow>
                ) : card.dimensions.length > 2 ? (
                  renderGrid(rows)
                ) : (
                  rows.map(row => renderRow(row, true))
                ))}
            </Fragment>
          )
        })}
        {rest > 0 && (
          <TableRow className="hover:bg-transparent">
            <TableCell colSpan={width} className="py-1">
              <Button
                variant="ghost"
                size="sm"
                className="text-muted-foreground"
                onClick={() => setShownLines(shown => ({ ...shown, [name]: limit + LINES_MORE }))}
              >
                Show {Math.min(rest, LINES_MORE)} more
              </Button>
            </TableCell>
          </TableRow>
        )}
      </>
    )
  }

  return (
    // Unsaved rates: every close path asks once before discarding them.
    <SidePanel open onOpenChange={open => !open && onClose()} size="lg" dirty={staged}>
      <SidePanelHeader
        title={card?.name ?? 'Rate card'}
        description={card && <span className="font-mono">{card.code}</span>}
        actions={
          card && (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button variant="ghost" size="icon" className="h-7 w-7" aria-label="More">
                  <MoreHorizontalIcon className="h-4 w-4" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                {canEdit && (
                  <DropdownMenuItem onClick={() => setImporting(true)}>
                    Import CSV…
                  </DropdownMenuItem>
                )}
                <DropdownMenuItem onClick={exportCsv}>Export CSV</DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          )
        }
      />

      <SidePanelBody className="pt-4">
        {cardQuery.isLoading || !card ? (
          <div className="p-4 text-center">
            <Spinner />
          </div>
        ) : (
          <Tabs
            value={view}
            onValueChange={value => {
              setView(value as 'rates' | 'history')
              setHistoryOf(undefined)
            }}
          >
            <TabsList variant="underline" className="mb-4 w-full">
              <TabsTrigger value="rates">Rates</TabsTrigger>
              <TabsTrigger value="history">History</TabsTrigger>
            </TabsList>
            <TabsContent value="rates" className="mt-0">
              {unrated && (
                <Alert variant="warning" className="mb-3">
                  <AlertTitle>
                    {unrated.values.length
                      ? 'Usage seen on this metric has no rate'
                      : 'Anything else has no rate'}
                  </AlertTitle>
                  <AlertDescription>
                    {unrated.values.length > 0 && (
                      <p>
                        {unrated.values
                          .map(
                            ({ dimension, values }) =>
                              `${dimensionName(dimension)}: ${values.join(', ')}`
                          )
                          .join(' · ')}
                      </p>
                    )}
                    <p>
                      Invoices with usage no row matches wait for a rate before they are issued.
                      Rate it, give Anything else a rate, or leave such usage unbilled.
                    </p>
                  </AlertDescription>
                </Alert>
              )}
              {card.dimensions.map(dimension => (
                <datalist key={dimension} id={`rate-card-values-${dimension}`}>
                  {seen[dimension]?.map(value => (
                    <option key={value} value={value} />
                  ))}
                </datalist>
              ))}
              <Slot name="rateCardSheet.sections" card={card} onRatesChanged={onRatesChanged} />
              <p className="mb-3 text-sm">{rateCardHeading(card, metric?.unitLabel, creditName)}</p>
              {!empty && (lined || keyed > 12 || narrowed) && (
                <div className="mb-3 flex flex-wrap items-center gap-2">
                  <ListToolbarSearch
                    value={query.search}
                    onChange={search => setQuery(q => ({ ...q, search }))}
                    placeholder="Search rows"
                  />
                  {localFilters.length > 0 && <FilterBar local={localFilters} />}
                  {narrowed && (
                    <span className="ml-auto text-xs tabular-nums text-muted-foreground">
                      {lined
                        ? `${visibleLines.length} of ${lineList.length} ${lineNoun(lineList.length)}`
                        : `${matched} of ${keyed}`}
                    </span>
                  )}
                </div>
              )}
              {empty ? (
                <div className="rounded-md border border-dashed border-border px-4 py-8 text-center">
                  <p className="text-sm text-muted-foreground">{emptyText()}</p>
                  {canEdit && (
                    <Button variant="outline" size="sm" hasIcon className="mt-3" onClick={addRow}>
                      <PlusIcon className="h-4 w-4" />
                      Add a row
                    </Button>
                  )}
                </div>
              ) : (
                <>
                  <Table containerClassName="rounded-md border border-border">
                    <TableHeader>
                      <TableRow>
                        {card.dimensions.map(dimension => (
                          <TableHead key={dimension}>{dimensionName(dimension)}</TableHead>
                        ))}
                        {columns.map(column => (
                          <TableHead key={column} className="h-auto w-36 py-2 text-right">
                            <div>{columnLabel(column)}</div>
                            <div className="text-[11px] font-normal">{per}</div>
                          </TableHead>
                        ))}
                        <TableHead className="w-10" />
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {lined
                        ? lineGroups.map((group, index) => (
                            <Fragment key={group.label ?? `lines-${index}`}>
                              {group.label && (
                                <TableRow className="hover:bg-transparent">
                                  <TableCell
                                    colSpan={width}
                                    className="bg-muted/40 py-1.5 text-xs font-medium text-muted-foreground"
                                  >
                                    {group.label}
                                    <span className="ml-1.5 font-normal tabular-nums">
                                      {group.lines.length} {lineNoun(group.lines.length)}
                                    </span>
                                  </TableCell>
                                </TableRow>
                              )}
                              {renderLines(group)}
                            </Fragment>
                          ))
                        : groups.map((group, index) => (
                            <Fragment key={group.label ?? `rows-${index}`}>
                              {group.label && (
                                <TableRow className="hover:bg-transparent">
                                  <TableCell
                                    colSpan={width}
                                    className="bg-muted/40 py-1.5 text-xs font-medium text-muted-foreground"
                                  >
                                    {group.label}
                                    <span className="ml-1.5 font-normal tabular-nums">
                                      {group.rows.length}
                                    </span>
                                  </TableCell>
                                </TableRow>
                              )}
                              {group.rows.map(row => renderRow(row))}
                            </Fragment>
                          ))}
                      {tailRows.map(row => renderRow(row))}
                      {narrowed &&
                        (lined
                          ? visibleLines.length === 0 && tailRows.length === 0
                          : matched === 0) && (
                          <TableRow className="hover:bg-transparent">
                            <TableCell
                              colSpan={width}
                              className="py-6 text-center text-sm text-muted-foreground"
                            >
                              No rows match
                            </TableCell>
                          </TableRow>
                        )}
                    </TableBody>
                  </Table>
                  {canEdit && (
                    <Button variant="ghost" size="sm" hasIcon className="mt-2" onClick={addRow}>
                      <PlusIcon className="h-4 w-4" />
                      Add a row
                    </Button>
                  )}
                  <p className="mt-4 text-xs text-muted-foreground">
                    A cell left empty matches any value; a value ending in * matches every value it
                    starts with. When rows overlap, the most specific one applies.
                  </p>
                </>
              )}
            </TabsContent>
            <TabsContent value="history" className="mt-0">
              <RateCardHistory
                key={historyOf?.join('\u0001') ?? ''}
                cardId={card.id}
                service={service}
                entries={cardQuery.data?.entries ?? []}
                today={today}
                amount={amount}
                focus={historyOf}
                lined={
                  lined
                    ? {
                        lines: lineList,
                        groupOf: value => notes.line(value)?.group,
                        groups: notes.groups,
                        noun: lineNoun,
                      }
                    : undefined
                }
              />
            </TabsContent>
          </Tabs>
        )}
      </SidePanelBody>

      <SidePanelFooter
        status={
          canEdit && card && (view === 'rates' || staged) ? (
            staged ? (
              <>
                <span className="whitespace-nowrap text-[13px] text-foreground">
                  {count
                    ? `${count} ${count === 1 ? 'change applies' : 'changes apply'}`
                    : 'Changes apply'}{' '}
                  to usage from
                </span>
                <DatePicker
                  mode="single"
                  placeholder="Today"
                  className="h-8 w-40"
                  date={from}
                  onSelect={setFrom}
                  disabled={change.firstRatesOnly ? undefined : { before: new Date() }}
                />
                {backdated && !change.firstRatesOnly && (
                  <span className="text-xs text-destructive">
                    A change to an existing rate starts today or later.
                  </span>
                )}
              </>
            ) : (
              'Type a rate to set it, clear it to remove it. Nothing changes until you save.'
            )
          ) : undefined
        }
      >
        {canEdit && card && staged ? (
          <>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="text-muted-foreground"
              onClick={() => {
                setDraft(emptyDraft)
                setFrom(undefined)
                setRefused(undefined)
                setKept([])
              }}
            >
              Discard
            </Button>
            <Button
              type="button"
              variant="primary"
              size="sm"
              data-panel-primary
              // Staged rates of models still loading (an import) aren't in `change` yet.
              disabled={
                !count ||
                invalid ||
                (backdated && !change.firstRatesOnly) ||
                save.isPending ||
                cardQuery.isPlaceholderData
              }
              onClick={() =>
                save.mutate({
                  rateCardId: card.id,
                  effectiveFrom: from ? isoDay(from) : undefined,
                  rates: change.rates,
                  remove: change.remove,
                })
              }
            >
              Save rates
            </Button>
          </>
        ) : (
          <SidePanelCancel>Close</SidePanelCancel>
        )}
      </SidePanelFooter>

      {notes.dialogs.map((dialog, index) => (
        <Fragment key={index}>{dialog}</Fragment>
      ))}
      {importing && card && (
        <ImportDialog card={card} onClose={() => setImporting(false)} onImport={stageImport} />
      )}
    </SidePanel>
  )
}

const ImportDialog = ({
  card,
  onClose,
  onImport,
}: {
  card: RateCard
  onClose: () => void
  onImport: (lines: RateLine[]) => void
}) => {
  const [text, setText] = useState('')
  const money = isMoney(card)
  const shape = [...card.dimensions, ...(money ? ['currency'] : []), 'rate'].join(', ')

  const submit = () => {
    const parsed = parseRateLines(text, card.dimensions.length, money)
    if ('error' in parsed) toast.error(parsed.error)
    else onImport(parsed.lines)
  }

  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent size="md">
        <DialogHeader>
          <DialogTitle>Import rates</DialogTitle>
          <DialogDescription>
            One rate per line: {shape}. The rates fill the table; nothing is saved until you save
            it.
          </DialogDescription>
        </DialogHeader>
        <Textarea
          rows={8}
          className="font-mono text-xs"
          value={text}
          onChange={event => setText(event.target.value)}
          placeholder={[...card.dimensions.map(() => '*'), ...(money ? ['USD'] : []), '2.50'].join(
            ','
          )}
        />
        <Input
          type="file"
          accept=".csv,.tsv,text/csv,text/plain"
          onChange={async event => {
            const file = event.target.files?.[0]
            if (file) setText(await file.text())
          }}
        />
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <Button onClick={submit} disabled={!text.trim()}>
            Fill the table
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
