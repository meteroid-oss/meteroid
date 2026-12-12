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
import { MoreHorizontalIcon, PlusIcon } from 'lucide-react'
import { Fragment, useMemo, useState } from 'react'
import { toast } from 'sonner'

import { ListToolbarSearch } from '@/components/layouts/ListPageLayout'
import { Slot } from '@/edition'
import { FilterBar, optionField } from '@/features/filters/FilterBar'
import { useCreditUnit } from '@/features/pricing/CreditUnitPriceFields'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { rpcErrorMessage } from '@/lib/rpcError'
import { downloadCsv } from '@/lib/utils/csv'
import { formatCurrencyNoRounding } from '@/lib/utils/numbers'
import { getBillableMetric } from '@/rpc/api/billablemetrics/v1/billablemetrics-BillableMetricsService_connectquery'
import { discoverPropertyValues } from '@/rpc/api/eventinsights/v1/eventinsights-EventInsightsService_connectquery'
import { RateCardUnmatched, type RateCard } from '@/rpc/api/ratecards/v1/models_pb'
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
import { BADGE_VARIANTS, filterRows, groupRows, isNarrowed, type RowQuery } from './rowNotes'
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
  const cardQuery = service.useCard(id)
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
  const [query, setQuery] = useState<RowQuery>({ search: '', chosen: {} })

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
  const columns = card ? columnsOf(card, tenantCurrencies ?? [], rows, draft, only) : []
  const change = useMemo(() => changeOf(rows, draft), [rows, draft])
  const count = change.rates.length + change.remove.length
  const invalid = Object.keys(change.errors).length > 0
  const backdated = from !== undefined && isoDay(from) < today
  const staged = count > 0 || invalid || draft.added.length > 0 || draft.removed.length > 0
  const empty = !shown.some(row => row.added || Object.keys(row.cells).length > 0)

  const onRatesChanged = () => {
    cardQuery.refetch()
    queryClient.invalidateQueries({ queryKey: service.changesKey })
  }
  const notes = useRowNotes({
    cardId: id,
    purpose: service.purpose,
    card,
    rates: cardQuery.data?.rates ?? [],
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
  const groups = groupRows(visible, row => noteOf(row.key)?.group, notes.groups)
  const width = (card?.dimensions.length ?? 0) + columns.length + 1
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
      cardQuery.refetch()
      queryClient.invalidateQueries({ queryKey: service.changesKey })
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The rates could not be saved')),
  })

  const edit = (rowId: string, column: string, text: string) => {
    const accepted = acceptRateInput(text)
    setRefused(accepted === undefined ? `${rowId}/${column}` : undefined)
    if (accepted === undefined) return
    setDraft(d => ({
      ...d,
      edits: { ...d.edits, [rowId]: { ...d.edits[rowId], [column]: accepted } },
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
  const remove = (row: Row) =>
    setDraft(d => {
      if (!row.added) return { ...d, removed: [...d.removed, row.id] }
      const edits = { ...d.edits }
      delete edits[row.id]
      return { ...d, edits, added: d.added.filter(a => a.id !== row.id) }
    })
  const restore = (row: Row) =>
    setDraft(d => ({ ...d, removed: d.removed.filter(r => r !== row.id) }))
  const showHistory = (key?: string[]) => {
    setHistoryOf(key)
    setView('history')
  }

  const exportCsv = () => {
    if (!card) return
    const header = [...card.dimensions, ...(isMoney(card) ? ['currency'] : []), 'rate']
    downloadCsv(`${card.code}-rates.csv`, header, exportLines(card, rows))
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
      ? unratedAfter(rows, draft, card.dimensions, seen)
      : undefined
  const unrated =
    unratedCheck && (unratedCheck.values.length > 0 || staged) ? unratedCheck : undefined

  const unmatchedHint =
    card?.onUnmatched === RateCardUnmatched.IGNORE
      ? 'Leave it empty to leave that usage unbilled.'
      : 'Leave it empty to hold the invoice until you price it.'

  const renderRow = (row: Row) => {
    if (!card) return null
    const removed = draft.removed.includes(row.id)
    // A stored row with rates has a history; one added in the draft none.
    const rated = !row.added && Object.keys(row.cells).length > 0
    const label = Object.values(row.cells).find(c => c.label)?.label
    const note = row.added ? undefined : noteOf(row.key)
    const actions = removed ? [] : (note?.actions ?? [])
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
            <TableCell key={i} className="align-top">
              {pattern === '*' ? (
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
                  onChange={event => edit(row.id, column, event.target.value)}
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
        <TableCell className="align-top">
          {(rated || actions.length > 0 || (canEdit && (removed || row.added))) && (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button variant="ghost" size="icon" className="h-8 w-8" aria-label="Row actions">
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
          )}
        </TableCell>
      </TableRow>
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
              {!empty && (keyed > 12 || narrowed) && (
                <div className="mb-3 flex flex-wrap items-center gap-2">
                  <ListToolbarSearch
                    value={query.search}
                    onChange={search => setQuery(q => ({ ...q, search }))}
                    placeholder="Search rows"
                  />
                  {localFilters.length > 0 && <FilterBar local={localFilters} />}
                  {narrowed && (
                    <span className="ml-auto text-xs tabular-nums text-muted-foreground">
                      {matched} of {keyed}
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
                      {groups.map((group, index) => (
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
                          {group.rows.map(renderRow)}
                        </Fragment>
                      ))}
                      {narrowed && matched === 0 && (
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
              }}
            >
              Discard
            </Button>
            <Button
              type="button"
              variant="primary"
              size="sm"
              data-panel-primary
              disabled={
                !count || invalid || (backdated && !change.firstRatesOnly) || save.isPending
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
        <ImportDialog
          card={card}
          onClose={() => setImporting(false)}
          onImport={lines => {
            setDraft(d => importLines(rows, d, lines))
            setImporting(false)
            toast.success(`${lines.length} rates staged: save to apply them`)
          }}
        />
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
