import { Badge, Button, Input, Skeleton, Spinner, cn } from '@md/ui'
import { formatDistanceToNow } from 'date-fns'
import { ArrowRightIcon, ChevronRightIcon } from 'lucide-react'
import { Fragment, useMemo, useState, type ReactNode } from 'react'

import { useDebounceValue } from '@/hooks/useDebounce'
import { ActorType } from '@/rpc/api/activity/v1/activity_pb'
import { RateCardChangeKind, type RateCardChange } from '@/rpc/api/ratecards/v1/ratecards_pb'

import {
  filterHistory,
  historiesByLine,
  keyLabel,
  lineHistories,
  rateHistory,
  shortDay,
  withdrawal,
  type KeyHistory,
} from './history'
import { CREDITS } from './rateTable'
import { LINES_MORE, LINES_OPENED_BY_SEARCH, LINES_SHOWN, lineMatches } from './rowLines'
import { groupLines } from './rowNotes'
import { coreRateCards, type RateCardService } from './service'

import type { RateCardEntry, RateCardLine } from '@/rpc/api/ratecards/v1/models_pb'

/** A large card's lines, as its Rates tab shows them. */
export interface HistoryLines {
  lines: RateCardLine[]
  groupOf: (value: string) => string | undefined
  groups: string[]
  noun: (count: number) => string
}

/** A rate as the sheet shows it in a column: a currency, or the card's credit unit. */
type Amount = (rate: string, column: string) => string

const CHANGES_PAGE = 20
const CHANGE_LINES_SHOWN = 5

/**
 * A card's rates over time, a line per key and currency, and its change log: who set which rates
 * when, the scheduled ones replaced or withdrawn before their day included.
 */
export const RateCardHistory = ({
  cardId,
  service = coreRateCards,
  entries,
  today,
  amount,
  focus,
  lined,
}: {
  cardId: string
  service?: RateCardService
  entries: RateCardEntry[]
  today: string
  amount: Amount
  /** A row whose history to show first: the filter starts on its key. */
  focus?: string[]
  /** Set on a large card: its rates over time by line, each line's read once opened. */
  lined?: HistoryLines
}) => (
  <div className="space-y-6">
    {lined ? (
      <LinesOverTime
        cardId={cardId}
        service={service}
        lined={lined}
        today={today}
        amount={amount}
        focus={focus}
      />
    ) : (
      <RatesOverTime entries={entries} today={today} amount={amount} focus={focus} />
    )}
    <ChangeLog cardId={cardId} amount={amount} service={service} />
  </div>
)

const OverTimeHeading = ({ children }: { children?: ReactNode }) => (
  <div className="flex items-end justify-between gap-4">
    <div>
      <h3 className="text-sm font-medium">Rates over time</h3>
      <p className="text-xs text-muted-foreground">
        Every rate each row has had. A change applies from its day: earlier days keep the rates they
        were billed at.
      </p>
    </div>
    {children}
  </div>
)

const RatesOverTime = ({
  entries,
  today,
  amount,
  focus,
}: {
  entries: RateCardEntry[]
  today: string
  amount: Amount
  focus?: string[]
}) => {
  const [filter, setFilter] = useState(() => (focus ? keyLabel(focus) : ''))
  const histories = useMemo(() => rateHistory(entries, today), [entries, today])
  const shown = filterHistory(histories, filter)

  return (
    <section className="space-y-2">
      <OverTimeHeading>
        {(histories.length > 6 || filter) && (
          <Input
            className="h-8 w-48 shrink-0"
            placeholder="Filter rows"
            value={filter}
            onChange={event => setFilter(event.target.value)}
          />
        )}
      </OverTimeHeading>
      {shown.length === 0 ? (
        <p className="text-sm text-muted-foreground">
          {histories.length ? 'No row matches.' : 'No rates yet.'}
        </p>
      ) : (
        <div className="divide-y divide-border rounded-md border border-border">
          {shown.map(history => (
            <KeyTimeline key={history.id} history={history} amount={amount} />
          ))}
        </div>
      )}
    </section>
  )
}

/**
 * A large card's rates over time, a line per value of its first dimension: only the lines
 * opened (or left by a search of a few) are read, so any card size opens at once.
 */
const LinesOverTime = ({
  cardId,
  service,
  lined,
  today,
  amount,
  focus,
}: {
  cardId: string
  service: RateCardService
  lined: HistoryLines
  today: string
  amount: Amount
  focus?: string[]
}) => {
  const focused = focus?.[0] !== undefined && focus[0] !== '*' ? focus[0] : undefined
  const [text, setText] = useState(focused ?? '')
  const [opened, setOpened] = useState<string[]>(focused ? [focused] : [])
  const [shownLines, setShownLines] = useState<Record<string, number>>({})
  const search = useDebounceValue(text.trim(), 300)
  const lowered = search.toLowerCase()

  const found = service.useLines(cardId, search).data?.lines
  const foundBy = new Map((search ? (found ?? []) : []).map(line => [line.value, line]))
  const visible = lined.lines
    .filter(line => lineMatches(line.value, lowered, foundBy, lined.groupOf(line.value)))
    .map(line => foundBy.get(line.value) ?? line)
  const openedBySearch =
    search && visible.length <= LINES_OPENED_BY_SEARCH ? visible.map(line => line.value) : []
  const open = new Set([...opened, ...openedBySearch])

  const firstValues = [...new Set(['*', ...open])].sort()
  const entries = service.useCard(cardId, firstValues).data?.entries
  const { byLine, rest } = useMemo(
    () => historiesByLine(rateHistory(entries ?? [], today)),
    [entries, today]
  )
  const restShown = filterHistory(rest, search)
  const groups = groupLines(visible, line => lined.groupOf(line.value), lined.groups)
  const toggle = (value: string) =>
    setOpened(values =>
      values.includes(value) ? values.filter(v => v !== value) : [...values, value]
    )

  return (
    <section className="space-y-2">
      <OverTimeHeading>
        <Input
          className="h-8 w-48 shrink-0"
          placeholder="Search rows"
          value={text}
          onChange={event => setText(event.target.value)}
        />
      </OverTimeHeading>
      {visible.length === 0 && restShown.length === 0 ? (
        <p className="text-sm text-muted-foreground">
          {search ? 'No row matches.' : 'No rates yet.'}
        </p>
      ) : (
        <div className="divide-y divide-border rounded-md border border-border">
          {groups.map((group, index) => {
            const name = group.label ?? ''
            const limit = search ? group.lines.length : (shownLines[name] ?? LINES_SHOWN)
            const more = group.lines.length - limit
            return (
              <Fragment key={group.label ?? `lines-${index}`}>
                {group.label && (
                  <div className="bg-muted/40 px-3 py-1.5 text-xs font-medium text-muted-foreground">
                    {group.label}
                    <span className="ml-1.5 font-normal tabular-nums">
                      {group.lines.length} {lined.noun(group.lines.length)}
                    </span>
                  </div>
                )}
                {group.lines.slice(0, limit).map(line => {
                  const isOpen = open.has(line.value)
                  const histories = byLine.get(line.value)
                  return (
                    <div key={line.value}>
                      <button
                        type="button"
                        className="flex w-full items-center gap-2 px-3 py-2 text-left"
                        aria-expanded={isOpen}
                        onClick={() => toggle(line.value)}
                      >
                        <ChevronRightIcon
                          className={cn(
                            'h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform',
                            isOpen && 'rotate-90'
                          )}
                        />
                        <span className="font-mono text-sm">{line.value}</span>
                        <span className="text-xs text-muted-foreground">
                          {line.rows} {line.rows === 1 ? 'rate' : 'rates'}
                        </span>
                        {line.nextChange && (
                          <span className="ml-auto text-[11px] text-muted-foreground">
                            Changes from {shortDay(line.nextChange)}
                          </span>
                        )}
                      </button>
                      {isOpen &&
                        (histories ? (
                          <div className="divide-y divide-border border-t border-border pl-6">
                            {focusedFirst(lineHistories(histories, search), focus).map(history => (
                              <KeyTimeline
                                key={history.id}
                                history={history}
                                amount={amount}
                                inLine
                                focused={sameKey(history.key, focus)}
                              />
                            ))}
                          </div>
                        ) : (
                          <div className="border-t border-border py-3 text-center">
                            <Spinner />
                          </div>
                        ))}
                    </div>
                  )
                })}
                {more > 0 && (
                  <div className="px-3 py-1">
                    <Button
                      variant="ghost"
                      size="sm"
                      className="text-muted-foreground"
                      onClick={() =>
                        setShownLines(shown => ({ ...shown, [name]: limit + LINES_MORE }))
                      }
                    >
                      Show {Math.min(more, LINES_MORE)} more
                    </Button>
                  </div>
                )}
              </Fragment>
            )
          })}
          {restShown.map(history => (
            <KeyTimeline key={history.id} history={history} amount={amount} />
          ))}
        </div>
      )}
    </section>
  )
}

const sameKey = (key: string[], other: string[] | undefined) =>
  !!other && key.length === other.length && key.every((p, i) => p === other[i])

/** The asked row's histories first: a line's other rows stay shown under them. */
const focusedFirst = (histories: KeyHistory[], focus: string[] | undefined) =>
  focus
    ? [
        ...histories.filter(h => sameKey(h.key, focus)),
        ...histories.filter(h => !sameKey(h.key, focus)),
      ]
    : histories

const KeyTimeline = ({
  history,
  amount,
  inLine,
  focused,
}: {
  history: KeyHistory
  amount: Amount
  /** Under its line: the line already names the first dimension's value. */
  inLine?: boolean
  /** The row whose history was asked for. */
  focused?: boolean
}) => {
  const column = history.currency ?? CREDITS
  return (
    <div className={cn('flex gap-4 px-3 py-2', focused && 'bg-muted/40')}>
      <div className="w-44 shrink-0 min-w-0">
        <div className={cn('truncate text-sm', !history.anyOther && 'font-mono')}>
          {inLine ? keyLabel(history.key.slice(1), { anyOther: false }) : keyLabel(history.key)}
        </div>
        {history.currency && (
          <div className="text-[11px] text-muted-foreground">{history.currency}</div>
        )}
      </div>
      <ol className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1 text-xs">
        {history.steps.map((step, i) => (
          <li key={step.id} className="flex items-center gap-1.5">
            {i > 0 && <ArrowRightIcon className="h-3 w-3 text-muted-foreground" />}
            <span
              className={cn(
                'font-mono tabular-nums',
                step.standing === 'past' && 'text-muted-foreground',
                step.standing === 'current' && 'font-medium'
              )}
            >
              {step.rate === undefined ? 'removed' : amount(step.rate, column)}
            </span>
            <span className="text-[11px] text-muted-foreground">{shortDay(step.from)}</span>
            {step.standing === 'current' && step.rate !== undefined && (
              <Badge variant="secondary" size="sm">
                In force
              </Badge>
            )}
            {step.standing === 'scheduled' && (
              <Badge variant="outline" size="sm">
                Scheduled
              </Badge>
            )}
          </li>
        ))}
      </ol>
    </div>
  )
}

type Page = { changes: RateCardChange[]; cursor?: string }

const ChangeLog = ({
  cardId,
  amount,
  service,
}: {
  cardId: string
  amount: Amount
  service: RateCardService
}) => {
  // Each "Load more" keeps the page shown and reads the next one, as the activity timeline does.
  const [pages, setPages] = useState<Page[]>([])
  const query = service.useChanges({
    rateCardId: cardId,
    cursor: pages.at(-1)?.cursor,
    limit: CHANGES_PAGE,
  })
  const live = query.data?.changes ?? []
  const changes = [...pages.flatMap(page => page.changes), ...live]
  const next = query.data?.nextCursor

  return (
    <section className="space-y-2">
      <div>
        <h3 className="text-sm font-medium">Changes</h3>
        <p className="text-xs text-muted-foreground">
          Who changed the rates, and when. A scheduled rate replaced before its day stays here.
        </p>
      </div>
      {query.isLoading && pages.length === 0 ? (
        <div className="space-y-2 py-2">
          <Skeleton height={14} width={240} />
          <Skeleton height={14} width={200} />
        </div>
      ) : changes.length === 0 ? (
        <p className="text-sm text-muted-foreground">No changes recorded yet.</p>
      ) : (
        <ul className="divide-y divide-border rounded-md border border-border">
          {changes.map(change => (
            <ChangeRow key={change.id} change={change} amount={amount} />
          ))}
        </ul>
      )}
      {next && (
        <Button
          variant="outline"
          size="sm"
          disabled={query.isFetching}
          onClick={() => setPages(p => [...p, { changes: live, cursor: next }])}
        >
          {query.isFetching ? 'Loading…' : 'Load more'}
        </Button>
      )}
    </section>
  )
}

function actorName(change: RateCardChange): string {
  if (change.actorName) return change.actorName
  switch (change.actorType) {
    case ActorType.SYSTEM:
      return 'System'
    case ActorType.API_TOKEN:
      return 'API token'
    case ActorType.OAUTH_APP:
      return 'OAuth app'
    case ActorType.WORKFLOW:
      return 'Workflow'
    default:
      return 'User'
  }
}

const ChangeRow = ({ change, amount }: { change: RateCardChange; amount: Amount }) => {
  const [open, setOpen] = useState(false)
  const occurred = new Date(change.occurredAt)
  const title =
    change.kind === RateCardChangeKind.CREATED
      ? 'Card created'
      : change.effectiveFrom
        ? `Rates from ${shortDay(change.effectiveFrom)}`
        : 'Rates changed'

  const lines = [
    ...change.rates.map((rate, i) => {
      const column = rate.currency ?? CREDITS
      return (
        <li key={`rate-${i}`} className="flex gap-3">
          <KeyCell keyPatterns={rate.key} currency={rate.currency} />
          <span className="shrink-0 font-mono tabular-nums">
            {rate.fromRate === undefined ? (
              <span className="font-sans text-muted-foreground">new · </span>
            ) : (
              <>
                <span className="text-muted-foreground">{amount(rate.fromRate, column)}</span>
                {' → '}
              </>
            )}
            {rate.toRate === undefined ? (
              <span className="font-sans">removed</span>
            ) : (
              amount(rate.toRate, column)
            )}
          </span>
        </li>
      )
    }),
    ...change.withdrawn.map(entry => (
      <li key={`withdrawn-${entry.id}`} className="flex gap-3 text-muted-foreground">
        <KeyCell keyPatterns={entry.key} currency={entry.currency} />
        <span className="shrink-0">
          scheduled{' '}
          <span className="font-mono tabular-nums line-through">
            {entry.rate === undefined ? 'removal' : amount(entry.rate, entry.currency ?? CREDITS)}
          </span>{' '}
          from {shortDay(entry.effectiveFrom)}{' '}
          {withdrawal(change.rates, change.effectiveFrom, entry)}
        </span>
      </li>
    )),
  ]

  return (
    <li className="px-3 py-2">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-[13px] font-medium">{title}</span>
        <span className="whitespace-nowrap text-[11px] text-muted-foreground">
          <span className="font-medium text-foreground/80">{actorName(change)}</span> ·{' '}
          <time dateTime={change.occurredAt} title={occurred.toLocaleString()}>
            {formatDistanceToNow(occurred, { addSuffix: true })}
          </time>
        </span>
      </div>
      {lines.length > 0 && (
        <ul className="mt-1 space-y-0.5 text-xs">
          {open ? lines : lines.slice(0, CHANGE_LINES_SHOWN)}
        </ul>
      )}
      {lines.length > CHANGE_LINES_SHOWN && (
        <button
          type="button"
          className="mt-1 text-[11px] text-muted-foreground hover:text-foreground"
          onClick={() => setOpen(o => !o)}
        >
          {open ? 'Show less' : `${lines.length - CHANGE_LINES_SHOWN} more`}
        </button>
      )}
    </li>
  )
}

const KeyCell = ({ keyPatterns, currency }: { keyPatterns: string[]; currency?: string }) => (
  <span className="min-w-0 flex-1 truncate">
    <span className={cn(!keyPatterns.every(p => p === '*') && 'font-mono')}>
      {keyLabel(keyPatterns)}
    </span>
    {currency && <span className="ml-1.5 text-muted-foreground">{currency}</span>}
  </span>
)
