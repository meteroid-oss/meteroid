import { cn } from '@ui/lib'
import { createContext, useContext } from 'react'

import type { KeyboardEvent, ReactNode } from 'react'

/**
 * Applies the filter being edited (Add filter when adding, Done when editing). The value inputs
 * call it on Enter; it does nothing while the filter has no valid value.
 */
const FilterSubmitContext = createContext<() => void>(() => undefined)
export const useFilterSubmit = () => useContext(FilterSubmitContext)

/**
 * One filter's panel in its popover, the same when adding or editing: the field's name, the
 * operator and value under it, the actions in a footer. Enter in a field, or ⌘/Ctrl+Enter
 * anywhere (a searchable list keeps Enter for its highlighted row), submits.
 */
export const FilterPanel = ({
  title,
  onSubmit,
  footer,
  children,
}: {
  title: ReactNode
  onSubmit: () => void
  footer: ReactNode
  children: ReactNode
}) => {
  // Before a list sees it: ⌘/Ctrl+Enter applies rather than toggling the highlighted row.
  const onKeyDownCapture = (e: KeyboardEvent) => {
    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
      e.preventDefault()
      e.stopPropagation()
      onSubmit()
    }
  }
  // Enter in a text, number or date field applies; a list or a button keeps its own Enter.
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== 'Enter' || e.defaultPrevented) return
    if ((e.target as HTMLElement).tagName !== 'INPUT') return
    e.preventDefault()
    onSubmit()
  }

  return (
    <FilterSubmitContext.Provider value={onSubmit}>
      <div className="flex flex-col" onKeyDownCapture={onKeyDownCapture} onKeyDown={onKeyDown}>
        <div className="px-3 pb-2 pt-3 text-[13px] font-medium text-foreground">{title}</div>
        <div className="flex flex-col gap-2 px-3 pb-3">{children}</div>
        <div className="flex items-center justify-between gap-2 border-t border-foreground/12 px-3 py-2.5">
          {footer}
        </div>
      </div>
    </FilterSubmitContext.Provider>
  )
}

/** A row's checkbox in a list that takes several values: ticked, it fills; part of a group, a dash. */
export const CheckMark = ({ checked }: { checked: boolean | 'mixed' }) => (
  <span
    aria-hidden
    className={cn(
      'flex size-3.5 shrink-0 items-center justify-center rounded-[4px] border transition-colors',
      checked ? 'border-foreground bg-foreground text-background' : 'border-field-border bg-field'
    )}
  >
    {checked === true && (
      <svg viewBox="0 0 12 12" className="size-2.5 text-current" fill="none" aria-hidden>
        <path
          d="M2.5 6.2 5 8.5l4.5-5"
          stroke="currentColor"
          strokeWidth="1.75"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    )}
    {checked === 'mixed' && <span className="h-[1.5px] w-2 rounded-full bg-background" />}
  </span>
)

/** Under a list that takes several values: how many are picked, and a way to clear them. */
export const SelectionSummary = ({ count, onClear }: { count: number; onClear: () => void }) =>
  count > 0 ? (
    <div className="flex items-center justify-between px-1 text-xs text-muted-foreground">
      <span>{count} selected</span>
      <button
        type="button"
        onClick={onClear}
        className="rounded-sm px-1 text-xs text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      >
        Clear
      </button>
    </div>
  ) : null
