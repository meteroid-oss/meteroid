import { cn } from '@ui/lib'
import { Check } from 'lucide-react'
import { Fragment, useRef } from 'react'

import { CheckMark, SelectionSummary, useFilterSubmit } from './FilterPanel'

import type { KeyboardEvent } from 'react'

export interface ChecklistOption {
  value: string
  label: string
  /** With a group, options sit under it, and the group's row toggles them all (several only). */
  group?: string
  /**
   * Out of the list by default (ended, archived): listed last, under a hairline, unticked until
   * picked. Ticking one is what puts the filter's chip on the list.
   */
  outByDefault?: boolean
}

// Rows are 30px; past this many the list scrolls, by whole rows.
const VISIBLE_ROWS = 8

/**
 * A fixed set of options shown straight away in the filter's panel, no dropdown: checkboxes for
 * several values; for one, the pick ticked at the end of its row. Arrow keys move between rows, Space toggles, Enter applies.
 */
export const FilterChecklist = ({
  label,
  options,
  values,
  multi,
  onChange,
  autoFocus,
}: {
  label: string
  options: ChecklistOption[]
  values: string[]
  /** Several values (`is any of`, `contains`), or exactly one (`is`, `is not`). */
  multi: boolean
  onChange: (values: string[]) => void
  autoFocus?: boolean
}) => {
  const submit = useFilterSubmit()
  const list = useRef<HTMLDivElement>(null)
  const selected = new Set(values)

  const toggle = (value: string) => {
    // One value: picking chooses it (as the dropdown did); Remove or × drops the filter.
    if (!multi) return onChange([value])
    onChange(selected.has(value) ? values.filter(v => v !== value) : [...values, value])
  }
  const setGroup = (members: string[], on: boolean) =>
    onChange(
      on
        ? [...values, ...members.filter(v => !selected.has(v))]
        : values.filter(v => !members.includes(v))
    )

  // Roving focus over the rows: one list, arrow keys move, Home/End jump; Enter applies.
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === 'Enter') {
      e.preventDefault()
      submit()
      return
    }
    const rows = Array.from(list.current?.querySelectorAll<HTMLElement>('[data-row]') ?? [])
    const at = rows.indexOf(document.activeElement as HTMLElement)
    const target =
      e.key === 'ArrowDown'
        ? Math.min(at + 1, rows.length - 1)
        : e.key === 'ArrowUp'
          ? Math.max(at - 1, 0)
          : e.key === 'Home'
            ? 0
            : e.key === 'End'
              ? rows.length - 1
              : -1
    if (target < 0) return
    e.preventDefault()
    rows[target]?.focus()
  }

  const groups = Array.from(new Set(options.map(o => o.group)))
  let first = true
  const autoFocusFirst = () => {
    const focus = autoFocus && first
    first = false
    return focus
  }

  return (
    <div className="flex flex-col gap-1.5">
      <div
        ref={list}
        role="group"
        aria-label={label}
        onKeyDown={onKeyDown}
        className="-mx-1 flex flex-col gap-px overflow-y-auto"
        style={{ maxHeight: `calc(${VISIBLE_ROWS} * 31px)` }}
      >
        {options.length === 0 && (
          <p className="px-2 py-1.5 text-[13px] text-muted-foreground">No options.</p>
        )}
        {groups.map(group => {
          const members = options.filter(o => o.group === group)
          const count = members.filter(o => selected.has(o.value)).length
          return (
            <div key={group ?? ''} className="flex flex-col gap-px">
              {group && multi && (
                <Row
                  label={group}
                  checked={count === 0 ? false : count === members.length ? true : 'mixed'}
                  onToggle={() =>
                    setGroup(
                      members.map(o => o.value),
                      count < members.length
                    )
                  }
                  autoFocus={autoFocusFirst()}
                  strong
                />
              )}
              {group && !multi && (
                <p className="px-2 pb-0.5 pt-1.5 text-xs font-medium text-muted-foreground">
                  {group}
                </p>
              )}
              {[
                ...members.filter(o => !o.outByDefault),
                ...members.filter(o => o.outByDefault),
              ].map((o, i, ordered) => (
                <Fragment key={o.value}>
                  {/* The values out by default, set off from the ones in it. */}
                  {o.outByDefault && i > 0 && !ordered[i - 1].outByDefault && (
                    <div aria-hidden className="mx-2 my-1 h-px bg-foreground/10" />
                  )}
                  <Row
                    label={o.label}
                    checked={selected.has(o.value)}
                    radio={!multi}
                    onToggle={() => toggle(o.value)}
                    autoFocus={autoFocusFirst()}
                    inset={Boolean(group) && multi}
                  />
                </Fragment>
              ))}
            </div>
          )
        })}
      </div>
      {multi && <SelectionSummary count={values.length} onClear={() => onChange([])} />}
    </div>
  )
}

/** One option: its mark and label, the whole row the target. */
const Row = ({
  label,
  checked,
  onToggle,
  radio = false,
  inset = false,
  strong = false,
  autoFocus,
}: {
  label: string
  checked: boolean | 'mixed'
  onToggle: () => void
  radio?: boolean
  inset?: boolean
  strong?: boolean
  autoFocus?: boolean
}) => (
  <button
    type="button"
    data-row
    role={radio ? 'radio' : 'checkbox'}
    aria-checked={checked}
    onClick={onToggle}
    autoFocus={autoFocus}
    className={cn(
      'flex h-[30px] shrink-0 items-center gap-2 rounded-md px-2 text-left text-[13px] transition-colors hover:bg-foreground/[0.06] focus-visible:bg-foreground/[0.08] focus-visible:outline-none',
      inset && 'pl-7',
      strong ? 'font-medium text-foreground' : 'text-foreground/90'
    )}
  >
    {/* Several: a checkbox leads. One: the pick is ticked at the end, as in the app's menus. */}
    {!radio && <CheckMark checked={checked} />}
    <span className="truncate">{label}</span>
    {radio && checked === true && (
      <Check className="ml-auto size-3.5 shrink-0 text-foreground" aria-hidden />
    )}
  </button>
)
