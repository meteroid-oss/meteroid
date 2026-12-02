import { useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'

import type { ReactNode } from 'react'

const TOOLTIP_OFFSET = 14

/**
 * A Nivo tooltip's content drawn over the page at the pointer: the cards clip their overflow,
 * and Nivo draws its tooltip inside the chart. Above the pointer, flipped at the window's edges.
 */
export const FloatingTooltip = ({ children }: { children: ReactNode }) => {
  const anchor = useRef<HTMLSpanElement>(null)
  const box = useRef<HTMLDivElement>(null)
  const [pointer, setPointer] = useState<{ x: number; y: number } | null>(null)

  useLayoutEffect(() => {
    const at = anchor.current?.getBoundingClientRect()
    if (at) setPointer(p => p ?? { x: at.left, y: at.top + TOOLTIP_OFFSET })
    const move = (e: PointerEvent) => setPointer({ x: e.clientX, y: e.clientY })
    window.addEventListener('pointermove', move)
    return () => window.removeEventListener('pointermove', move)
  }, [])

  useLayoutEffect(() => {
    const el = box.current
    if (!el || !pointer) return
    const { width, height } = el.getBoundingClientRect()
    const right = pointer.x + TOOLTIP_OFFSET + width <= window.innerWidth
    const above = pointer.y - TOOLTIP_OFFSET - height >= 0
    const left = right ? pointer.x + TOOLTIP_OFFSET : pointer.x - TOOLTIP_OFFSET - width
    const top = above ? pointer.y - TOOLTIP_OFFSET - height : pointer.y + TOOLTIP_OFFSET
    el.style.transform = `translate(${Math.max(0, left)}px, ${Math.max(0, top)}px)`
    el.style.visibility = 'visible'
  })

  return (
    <>
      <span ref={anchor} />
      {createPortal(
        <div
          ref={box}
          className="pointer-events-none fixed left-0 top-0 z-50"
          style={{ visibility: 'hidden' }}
        >
          {children}
        </div>,
        document.body
      )}
    </>
  )
}
