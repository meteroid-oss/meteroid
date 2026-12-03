import { cn } from '@md/ui'
import { GripVerticalIcon } from 'lucide-react'
import {
  useId,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
} from 'react'
import { flushSync } from 'react-dom'

type SortableListProps<T> = {
  items: T[]
  getKey: (item: T) => string
  renderItem: (item: T) => ReactNode
  /** Receives the new order. Update local state right away (optimistically). */
  onReorder: (items: T[]) => void
  /** Item name used in the screen reader announcement. */
  getLabel?: (item: T) => string
  /** Only start a drag from an element with data-sortable-handle. */
  handle?: boolean
  /** An item that can't be picked up (a divider): it still steps aside for the others. */
  isFixed?: (item: T) => boolean
  /** The slot a dragged item would land in, as it changes; `undefined` once the drag ends. */
  onTargetChange?: (target: { from: number; to: number } | undefined) => void
  /** Read-only: no dragging and no keyboard moves. */
  disabled?: boolean
  /** Hint for screen readers on how to move an item. */
  hint?: string
  className?: string
}

type Drag = {
  pointerId: number
  startY: number
  from: number
  to: number
  lifted: boolean
  rows: HTMLElement[]
  rects: DOMRect[]
  gap: number
}

const LIFT_THRESHOLD = 4 // px a press must travel before it becomes a drag
const SETTLE_FALLBACK = 500 // ms, in case transitionend never fires
const INTERACTIVE = "a, button, input, select, textarea, label, [contenteditable='true']"

function moveItem<T>(list: T[], from: number, to: number): T[] {
  const next = list.slice()
  const [item] = next.splice(from, 1)
  next.splice(to, 0, item)
  return next
}

function prefersReducedMotion() {
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches
}

/**
 * A vertical list whose items are reordered by dragging (the whole row, or a handle) or with
 * Alt + Arrow Up / Down. A pressed row lifts after 4px, the rows it passes step aside by its
 * height, and on release it settles into its slot before the new order commits. Styles:
 * `mt-sortable` in main.css.
 */
export function SortableList<T>({
  items,
  getKey,
  renderItem,
  onReorder,
  getLabel,
  handle = false,
  isFixed,
  onTargetChange,
  disabled = false,
  hint = 'Press Alt with the up or down arrow to move an item.',
  className,
}: SortableListProps<T>) {
  const listRef = useRef<HTMLUListElement>(null)
  const drag = useRef<Drag | null>(null)
  const settling = useRef(false)
  const suppressClick = useRef(false)
  const hintId = useId()
  const [announcement, setAnnouncement] = useState('')

  const commit = (from: number, to: number) => {
    const next = moveItem(items, from, to)
    // Render the new order synchronously so the DOM and the reset below
    // land in the same frame: no flash of the old order.
    flushSync(() => onReorder(next))
    const name = getLabel ? getLabel(items[from]) : 'Item'
    setAnnouncement(`${name} moved to position ${to + 1} of ${next.length}.`)
  }

  const finish = (d: Drag) => {
    const list = listRef.current
    d.rows.forEach(r => (r.style.transition = 'none'))
    if (d.to !== d.from) commit(d.from, d.to)
    d.rows.forEach(r => {
      r.style.removeProperty('--sortable-shift')
      r.style.removeProperty('--sortable-y')
      delete r.dataset.state
    })
    list?.removeAttribute('data-dragging')
    void list?.offsetHeight // apply the reset before motion is switched back on
    d.rows.forEach(r => (r.style.transition = ''))
    settling.current = false
    onTargetChange?.(undefined)
  }

  const settle = (d: Drag, cancel: boolean) => {
    if (cancel) {
      d.to = d.from
      d.rows.forEach(r => r.style.setProperty('--sortable-shift', '0px'))
    }
    const { rects, from, to } = d
    const row = d.rows[from]
    const rest =
      to > from
        ? rects[to].bottom - rects[from].bottom
        : to < from
          ? rects[to].top - rects[from].top
          : 0

    settling.current = true
    suppressClick.current = true
    window.setTimeout(() => (suppressClick.current = false), 0)
    row.dataset.state = 'dropping'
    row.style.setProperty('--sortable-y', `${rest}px`)

    if (prefersReducedMotion()) {
      finish(d)
      return
    }

    let done = false
    let timer = 0
    const end = () => {
      if (done) return
      done = true
      row.removeEventListener('transitionend', onEnd)
      window.clearTimeout(timer)
      finish(d)
    }
    const onEnd = (e: TransitionEvent) => {
      if (e.target === row && (e.propertyName === 'translate' || e.propertyName === 'scale')) end()
    }
    row.addEventListener('transitionend', onEnd)
    timer = window.setTimeout(end, SETTLE_FALLBACK)
  }

  const onPointerDown = (e: PointerEvent<HTMLUListElement>) => {
    const list = listRef.current
    if (disabled || e.button !== 0 || !list || drag.current || settling.current) return
    const target = e.target as HTMLElement
    const row = target.closest<HTMLElement>('.mt-sortable-item')
    if (!row || row.parentElement !== list || row.dataset.fixed !== undefined) return
    if (handle ? !target.closest('[data-sortable-handle]') : target.closest(INTERACTIVE)) return

    const rows = Array.from(list.children) as HTMLElement[]
    const from = rows.indexOf(row)
    drag.current = {
      pointerId: e.pointerId,
      startY: e.clientY,
      from,
      to: from,
      lifted: false,
      rows,
      rects: rows.map(r => r.getBoundingClientRect()),
      gap: parseFloat(getComputedStyle(list).rowGap) || 0,
    }
  }

  const onPointerMove = (e: PointerEvent<HTMLUListElement>) => {
    const d = drag.current
    const list = listRef.current
    if (!d || !list || e.pointerId !== d.pointerId) return
    const dy = e.clientY - d.startY
    const row = d.rows[d.from]

    if (!d.lifted) {
      if (Math.abs(dy) < LIFT_THRESHOLD) return
      d.lifted = true
      try {
        list.setPointerCapture(e.pointerId)
      } catch {
        // The pointer is already gone; the drag still works without capture.
      }
      window.getSelection()?.removeAllRanges()
      list.setAttribute('data-dragging', '')
      row.dataset.state = 'dragging'
    }
    row.style.setProperty('--sortable-y', `${dy}px`)

    // Target slot: the last row whose midpoint the dragged row's centre has passed.
    const { rects, from } = d
    const center = rects[from].top + rects[from].height / 2 + dy
    const mid = (i: number) => rects[i].top + rects[i].height / 2
    let to = from
    for (let i = from + 1; i < rects.length && center > mid(i); i++) to = i
    for (let i = from - 1; i >= 0 && center < mid(i); i--) to = i
    if (to === d.to) return
    d.to = to
    onTargetChange?.({ from, to })

    // Rows between the old and new slot step aside by one dragged-row height.
    const step = rects[from].height + d.gap
    d.rows.forEach((r, i) => {
      if (i === from) return
      let shift = 0
      if (from < to && i > from && i <= to) shift = -step
      if (from > to && i >= to && i < from) shift = step
      r.style.setProperty('--sortable-shift', `${shift}px`)
    })
  }

  const onPointerEnd = (e: PointerEvent<HTMLUListElement>) => {
    const d = drag.current
    if (!d || e.pointerId !== d.pointerId) return
    drag.current = null
    if (d.lifted) settle(d, e.type === 'pointercancel')
  }

  // A drag ends with a click on the row; don't let that open or select it.
  const onClickCapture = (e: MouseEvent<HTMLUListElement>) => {
    if (!suppressClick.current) return
    e.preventDefault()
    e.stopPropagation()
  }

  // Keyboard alternative to dragging: Alt + Arrow Up / Down.
  const onKeyDown = (e: KeyboardEvent<HTMLLIElement>, index: number) => {
    if (disabled || !e.altKey || e.target !== e.currentTarget || drag.current || settling.current)
      return
    const to = e.key === 'ArrowUp' ? index - 1 : e.key === 'ArrowDown' ? index + 1 : null
    if (to === null || to < 0 || to >= items.length) return
    e.preventDefault()
    const key = getKey(items[index])
    commit(index, to)
    listRef.current?.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`)?.focus()
  }

  return (
    <>
      <ul
        ref={listRef}
        className={cn('mt-sortable', className)}
        data-handle={handle ? '' : undefined}
        data-disabled={disabled ? '' : undefined}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerEnd}
        onPointerCancel={onPointerEnd}
        onClickCapture={onClickCapture}
      >
        {items.map((item, index) => {
          const key = getKey(item)
          const fixed = isFixed?.(item) ?? false
          return (
            <li
              key={key}
              data-key={key}
              data-fixed={fixed ? '' : undefined}
              className="mt-sortable-item"
              tabIndex={fixed || disabled ? undefined : 0}
              aria-describedby={fixed || disabled ? undefined : hintId}
              onKeyDown={fixed ? undefined : e => onKeyDown(e, index)}
            >
              {renderItem(item)}
            </li>
          )
        })}
      </ul>
      <p id={hintId} hidden>
        {hint}
      </p>
      <div role="status" className="sr-only">
        {announcement}
      </div>
    </>
  )
}

/**
 * The drag handle: a small tab over the left edge of a `group/row` item (position it `relative`),
 * there on hover and while dragging. `handle`: the drag starts only here (`SortableList handle`).
 */
export const SortableGrip = ({ handle }: { handle?: boolean }) => (
  <span
    aria-hidden
    data-sortable-handle={handle ? '' : undefined}
    className="absolute -left-[7px] top-1/2 flex h-5 w-3.5 -translate-y-1/2 cursor-grab items-center justify-center rounded-[4px] border-[0.5px] border-foreground/12 bg-card text-muted-foreground opacity-0 shadow-sm transition-opacity group-hover/row:opacity-100 active:cursor-grabbing [@media(hover:none)]:opacity-100 [[data-state=dragging]_&]:opacity-100"
  >
    <GripVerticalIcon size={12} />
  </span>
)
