import * as DialogPrimitive from '@radix-ui/react-dialog'
import { ArrowLeftIcon, Cross2Icon } from '@radix-ui/react-icons'
import * as React from 'react'

import { cn } from '@ui/lib'

import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from './alert-dialog'
import { Button } from './button'
import { SheetOverlay, SheetPortal } from './sheet'

/**
 * The add and edit side panel: one shell for every create/edit form.
 *
 * - Header (`SidePanelHeader`): title, an optional line, a tag, actions that aren't the form's
 *   (a ⋯ menu), a Back arrow for a step, and close. It never scrolls.
 * - Body (`SidePanelBody`): the only scroll, with an optional 340px rail on the right for what the
 *   form produces (a preview, a code snippet). Sections (`SidePanelSection`) split by hairlines.
 * - Footer (`SidePanelFooter`): always there. A destructive action on the left (`start`), Cancel
 *   (`SidePanelCancel`) and the primary action, named verb + object, on the right.
 *
 * Widths: `sm` 440 (up to five fields), `md` 580 (a form in sections), `lg` 1040 (form + rail),
 * `xl` 1440 (a full editor). Closing with `dirty` set asks once: "Discard changes?". ⌘/Ctrl+Enter
 * presses the footer's primary action (the button marked `data-panel-primary`).
 */
export type SidePanelSize = 'sm' | 'md' | 'lg' | 'xl'

const WIDTH: Record<SidePanelSize, string> = {
  sm: 'sm:w-[440px]',
  md: 'sm:w-[580px]',
  lg: 'sm:w-[min(1040px,calc(100vw-16px))]',
  xl: 'sm:w-[min(1440px,calc(100vw-16px))]',
}

type PanelContext = {
  /** Close, asking first when there are unsaved changes. */
  requestClose: () => void
  size: SidePanelSize
}

const SidePanelContext = React.createContext<PanelContext | null>(null)

/** The panel's close (asks first when dirty), for Cancel and custom close buttons. */
export const useSidePanel = () => {
  const context = React.useContext(SidePanelContext)
  if (!context) throw new Error('useSidePanel must be used inside a SidePanel')
  return context
}

export type SidePanelProps = {
  open: boolean
  onOpenChange: (open: boolean) => void
  size?: SidePanelSize
  /** Unsaved changes: closing asks "Discard changes?" first. */
  dirty?: boolean
  /** Called on ⌘/Ctrl+Enter instead of pressing the footer's primary button. */
  onSubmitShortcut?: () => void
  className?: string
  children: React.ReactNode
} & Pick<
  React.ComponentPropsWithoutRef<typeof DialogPrimitive.Content>,
  'onOpenAutoFocus' | 'aria-describedby'
>

export const SidePanel = ({
  open,
  onOpenChange,
  size = 'md',
  dirty = false,
  onSubmitShortcut,
  className,
  children,
  onOpenAutoFocus,
  'aria-describedby': describedBy,
}: SidePanelProps) => {
  const [confirming, setConfirming] = React.useState(false)
  const contentRef = React.useRef<HTMLDivElement>(null)

  const requestClose = React.useCallback(() => {
    if (dirty) setConfirming(true)
    else onOpenChange(false)
  }, [dirty, onOpenChange])

  const context = React.useMemo(() => ({ requestClose, size }), [requestClose, size])

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey)) return
    event.preventDefault()
    if (onSubmitShortcut) return onSubmitShortcut()
    const primary = contentRef.current?.querySelector<HTMLButtonElement>(
      '[data-panel-primary]:not(:disabled)'
    )
    primary?.click()
  }

  return (
    <DialogPrimitive.Root
      open={open}
      onOpenChange={next => (next ? onOpenChange(true) : requestClose())}
    >
      <SheetPortal>
        <SheetOverlay className="mt-sheet-overlay" />
        <DialogPrimitive.Content
          ref={contentRef}
          onKeyDown={onKeyDown}
          onOpenAutoFocus={
            onOpenAutoFocus ??
            (event => {
              // The form's first field, not the header's close button (which would show a ring).
              event.preventDefault()
              const field = contentRef.current?.querySelector<HTMLElement>(
                'input:not([type=hidden]):not([disabled]), textarea:not([disabled]), select:not([disabled])'
              )
              ;(field ?? contentRef.current)?.focus({ preventScroll: true })
            })
          }
          aria-describedby={describedBy}
          className={cn(
            'mt-sheet fixed inset-y-0 right-0 z-50 flex h-full w-full flex-col overflow-hidden bg-background shadow-lg dark:bg-[#171717]',
            'sm:inset-y-2 sm:right-2 sm:h-auto sm:rounded-[10px] sm:border-[0.5px] sm:border-foreground/12 sm:shadow-[0_0_0_1px_rgba(0,0,0,0.6),0_4px_6px_-4px_rgba(16,24,40,0.1),0_10px_15px_-3px_rgba(0,0,0,0.1)]',
            WIDTH[size],
            className
          )}
        >
          <SidePanelContext.Provider value={context}>{children}</SidePanelContext.Provider>
        </DialogPrimitive.Content>
      </SheetPortal>
      <AlertDialog open={confirming} onOpenChange={setConfirming}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Discard changes?</AlertDialogTitle>
            <AlertDialogDescription>
              What you changed in this panel will be lost.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Keep editing</AlertDialogCancel>
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                setConfirming(false)
                onOpenChange(false)
              }}
            >
              Discard
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </DialogPrimitive.Root>
  )
}

const iconButton =
  'flex size-7 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-foreground/[0.06] hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring'

export const SidePanelHeader = ({
  title,
  description,
  tag,
  actions,
  onBack,
  className,
}: {
  title: React.ReactNode
  /** One short line under the title; kept for screen readers when absent. */
  description?: React.ReactNode
  /** A status tag beside the title. */
  tag?: React.ReactNode
  /** Actions that aren't the form's, e.g. a ⋯ menu. Never the primary action. */
  actions?: React.ReactNode
  /** A step inside the panel: a Back arrow before the title. */
  onBack?: () => void
  className?: string
}) => {
  const { requestClose } = useSidePanel()
  return (
    <div
      className={cn(
        'flex shrink-0 items-start gap-2 border-b-[0.5px] border-foreground/[0.1] py-3.5 pl-6 pr-3',
        className
      )}
    >
      {onBack && (
        <button
          type="button"
          onClick={onBack}
          aria-label="Back"
          className={cn(iconButton, '-ml-2')}
        >
          <ArrowLeftIcon className="size-4" />
        </button>
      )}
      <div className="flex min-w-0 flex-1 flex-col gap-0.5 pt-0.5">
        <div className="flex min-w-0 items-center gap-2">
          <DialogPrimitive.Title className="truncate text-[15px] font-medium leading-6 text-foreground">
            {title}
          </DialogPrimitive.Title>
          {tag}
        </div>
        {description ? (
          <DialogPrimitive.Description className="text-[13px] text-muted-foreground">
            {description}
          </DialogPrimitive.Description>
        ) : (
          <DialogPrimitive.Description className="sr-only">{title}</DialogPrimitive.Description>
        )}
      </div>
      {actions && <div className="flex shrink-0 items-center gap-1">{actions}</div>}
      <button type="button" onClick={requestClose} aria-label="Close" className={iconButton}>
        <Cross2Icon className="size-3.5" />
      </button>
    </div>
  )
}

/** The only scroll. With `rail`, a 340px column on the right (lg and xl panels). */
export const SidePanelBody = ({
  children,
  rail,
  className,
  railClassName,
}: {
  children: React.ReactNode
  rail?: React.ReactNode
  className?: string
  railClassName?: string
}) => (
  <div className={cn('grid min-h-0 flex-1', rail && 'md:grid-cols-[minmax(0,1fr)_340px]')}>
    <div className={cn('min-h-0 overflow-y-auto px-6 pb-6 pt-1', className)}>{children}</div>
    {rail && (
      <aside
        className={cn(
          'hidden min-h-0 overflow-y-auto border-l-[0.5px] border-foreground/[0.1] bg-[hsl(240_4.8%_97.6%)] p-5 md:block dark:bg-[hsl(40_3.5%_7.5%)]',
          railClassName
        )}
      >
        {rail}
      </aside>
    )}
  </div>
)

/** A section of the body: hairlines between sections, a 14px semibold heading 16px over it. */
export const SidePanelSection = ({
  title,
  actions,
  children,
  className,
}: {
  title?: React.ReactNode
  /** Beside the heading, e.g. a quiet "+ Add". */
  actions?: React.ReactNode
  children: React.ReactNode
  className?: string
}) => (
  <section
    className={cn(
      'border-b-[0.5px] border-foreground/[0.08] py-6 last:border-b-0 [&:first-child]:pt-5',
      className
    )}
  >
    {(title || actions) && (
      // The heading leads its section: a step larger and bolder, set apart from what it holds.
      <div className="mb-4 flex items-center justify-between gap-3">
        {title && <h3 className="text-sm font-semibold text-foreground">{title}</h3>}
        {actions && <div className="flex items-center gap-1">{actions}</div>}
      </div>
    )}
    <div className="flex flex-col gap-4">{children}</div>
  </section>
)

/** An error for the whole form, shown above the footer. */
export const SidePanelError = ({ children }: { children?: React.ReactNode }) =>
  children ? (
    <div
      role="alert"
      className="shrink-0 border-t-[0.5px] border-destructive/30 bg-destructive/[0.06] px-6 py-2.5 text-[13px] text-destructive"
    >
      {children}
    </div>
  ) : null

/**
 * Pinned: `start` on the left (a destructive action, quiet red), `status` beside it (e.g. "Unsaved
 * changes"), the actions on the right: `SidePanelCancel`, then the primary button marked
 * `data-panel-primary`.
 */
export const SidePanelFooter = ({
  start,
  status,
  children,
  className,
}: {
  start?: React.ReactNode
  status?: React.ReactNode
  children: React.ReactNode
  className?: string
}) => (
  <div
    className={cn(
      'flex shrink-0 items-center gap-2 border-t-[0.5px] border-foreground/[0.1] py-2.5 pl-4 pr-3',
      className
    )}
  >
    {start}
    <div className="flex min-w-0 flex-1 items-center gap-2 text-xs text-muted-foreground">
      {status}
    </div>
    {children}
  </div>
)

/** Cancel: closes, asking first when there are unsaved changes. */
export const SidePanelCancel = ({ children = 'Cancel' }: { children?: React.ReactNode }) => {
  const { requestClose } = useSidePanel()
  return (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      onClick={requestClose}
      className="text-muted-foreground"
    >
      {children}
    </Button>
  )
}

/** The footer's destructive action: quiet red, on the left. Confirm in `onClick`. */
export const SidePanelDestructive = ({
  children,
  ...props
}: React.ComponentPropsWithoutRef<typeof Button>) => (
  <Button
    type="button"
    variant="ghost"
    size="sm"
    className="text-destructive hover:bg-destructive/10 hover:text-destructive"
    {...props}
  >
    {children}
  </Button>
)
