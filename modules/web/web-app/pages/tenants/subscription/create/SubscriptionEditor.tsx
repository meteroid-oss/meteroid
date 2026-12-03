import { Button, Tooltip, TooltipContent, TooltipTrigger, cn } from '@md/ui'
import { PanelRight, X } from 'lucide-react'
import { createContext, useContext, useState } from 'react'
import { createPortal } from 'react-dom'
import { Link } from 'react-router'
import { useWizard } from 'react-use-wizard'

import { useBasePath } from '@/hooks/useBasePath'

import { SubscriptionSummary } from './SubscriptionSummary'

import type { ReactNode } from 'react'

export const SUBSCRIPTION_EDITOR_ID = 'subscription-editor'

interface EditorChrome {
  /** The header's right end, where the step puts its actions. */
  actions: HTMLElement | null
  setActions: (element: HTMLElement | null) => void
  /** The summary beside the step, per step: shown while editing, hidden on Review. */
  railShown: (step: number) => boolean
  toggleRail: (step: number) => void
}

const EditorChromeContext = createContext<EditorChrome>({
  actions: null,
  setActions: () => {},
  railShown: () => false,
  toggleRail: () => {},
})

/**
 * The new subscription over the whole window, as the quote editor is: a page of its own that
 * scrolls as one, its top bar held at the top.
 */
export const SubscriptionEditorShell = ({ children }: { children: ReactNode }) => {
  const [actions, setActions] = useState<HTMLElement | null>(null)
  // By step: the summary shows beside the deal, and waits to be asked for on Review.
  const [hidden, setHidden] = useState<Record<number, boolean>>({ 1: true })
  return (
    <EditorChromeContext.Provider
      value={{
        actions,
        setActions,
        railShown: step => !hidden[step],
        toggleRail: step => setHidden(prev => ({ ...prev, [step]: !prev[step] })),
      }}
    >
      <div
        id={SUBSCRIPTION_EDITOR_ID}
        className="fixed inset-0 z-40 flex flex-col overflow-y-auto bg-background text-[13px]"
      >
        {children}
      </div>
    </EditorChromeContext.Provider>
  )
}

/**
 * The top bar: close and name on the left; on the right the summary's toggle and the step's
 * actions (Continue to review, or Back and Create).
 */
export const SubscriptionEditorHeader = () => {
  const basePath = useBasePath()
  const { activeStep } = useWizard()
  const { setActions, railShown, toggleRail } = useContext(EditorChromeContext)
  const shown = railShown(activeStep)

  return (
    <header className="sticky top-0 z-30 flex h-12 shrink-0 items-center justify-between gap-3 border-b border-border bg-background px-3">
      <div className="flex min-w-0 items-center gap-3">
        <Tooltip>
          <TooltipTrigger asChild>
            <Link
              to={`${basePath}/subscriptions`}
              aria-label="Close"
              className="flex size-7 shrink-0 items-center justify-center rounded-[4px] text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
            >
              <X className="h-4 w-4" />
            </Link>
          </TooltipTrigger>
          <TooltipContent side="bottom">Close</TooltipContent>
        </Tooltip>
        <span aria-hidden className="h-4 w-px shrink-0 bg-border" />
        <h1 className="truncate text-[13px] font-medium text-foreground">New subscription</h1>
      </div>

      <div className="flex items-center gap-2">
        <Button
          type="button"
          variant="ghost"
          size="sm"
          hasIcon
          aria-pressed={shown}
          onClick={() => toggleRail(activeStep)}
          className="hidden sm:inline-flex [&_svg]:text-muted-foreground"
        >
          <PanelRight size={14} />
          {shown ? 'Hide summary' : 'Show summary'}
        </Button>
        <div ref={setActions} className="flex items-center gap-2" />
      </div>
    </header>
  )
}

/**
 * Under the top bar: the step in one centred column (720px at most), the summary beside it.
 * Narrower than a laptop, the summary goes under the step.
 */
export const SubscriptionEditorBody = ({ children }: { children?: ReactNode }) => {
  const { activeStep } = useWizard()
  const { railShown } = useContext(EditorChromeContext)
  return (
    <div className="flex flex-1 flex-col min-[1060px]:flex-row min-[1060px]:items-start">
      <div className="min-w-0 flex-1 px-4 pt-8 sm:px-[max(16px,3vw)]">
        <div className="mx-auto flex w-full max-w-[720px] flex-col">{children}</div>
      </div>
      {railShown(activeStep) && (
        <aside
          aria-label="Summary"
          className={cn(
            'flex shrink-0 flex-col gap-5 border-t border-border bg-[hsl(240_4.8%_97.6%)] px-6 py-7 dark:bg-black/[0.18]',
            'min-[1060px]:sticky min-[1060px]:top-12 min-[1060px]:h-[calc(100vh-48px)] min-[1060px]:w-[360px] min-[1060px]:overflow-auto min-[1060px]:border-l min-[1060px]:border-t-0'
          )}
        >
          <SubscriptionSummary />
        </aside>
      )}
    </div>
  )
}

/**
 * The end of a step: its way back and forward on the right, under a 0.5px rule. The same actions
 * sit in the top bar, on the right.
 */
export const StepActions = ({ children }: { children: ReactNode }) => {
  const { actions } = useContext(EditorChromeContext)
  return (
    <>
      <div className="mt-8 flex items-center justify-end gap-2 border-t-[0.5px] border-foreground/13 pb-6 pt-4">
        {children}
      </div>
      {actions && createPortal(children, actions)}
    </>
  )
}
