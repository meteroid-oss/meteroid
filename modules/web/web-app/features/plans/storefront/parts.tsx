import { cn } from '@md/ui'
import { ReactNode } from 'react'

/*
 * The Storefront's surfaces. A container sits on the page (the contained fill, a 13% hairline,
 * 8px corners); an island sits inside one (a fainter fill between the app's base and the surface,
 * a 9.2% hairline, 6px corners and a one-pixel drop). Rows inside are roomy, hairlines between.
 */

/** A container on the page. */
export const CONTAINER = 'rounded-lg border-[0.5px] border-foreground/13 bg-contained'

/** An island inside a container. */
export const ISLAND =
  'rounded-md border-[0.5px] border-foreground/[0.092] bg-[hsl(240_4.8%_97.6%)] shadow-[0_1px_1px_rgb(0_0_0/0.03)] dark:bg-white/[0.03] dark:shadow-[0_1px_1px_rgb(0_0_0/0.13)]'

/** A row's hover and its held state while its plan is open beside the list. */
export const ROW_HOVER = 'hover:bg-foreground/[0.025]'
export const ROW_SELECTED = 'bg-foreground/[0.045] hover:bg-foreground/[0.055]'

/** A square for an icon at the start of a row. */
export const IconBox = ({ children }: { children: ReactNode }) => (
  <span className="grid size-7 shrink-0 place-items-center rounded-md bg-secondary text-muted-foreground dark:bg-white/[0.06]">
    {children}
  </span>
)

/** A note under a section, in the faint foreground. */
export const Note = ({ children, className }: { children: ReactNode; className?: string }) => (
  <p className={cn('mt-2 text-xs text-faint-foreground', className)}>{children}</p>
)

/**
 * A setting in a container: its name and what it does now on the left, its control on the right
 * (240px wide, or as wide as a switch or a tag). Roomy: 13px above and below, no hairlines.
 */
export const SettingRow = ({
  title,
  detail,
  control,
  wide,
  children,
}: {
  title: ReactNode
  detail?: ReactNode
  control?: ReactNode
  /** The control takes the 240px column (a select, a field); off for a switch or a tag. */
  wide?: boolean
  /** Under the row, full width: e.g. a field that only shows for one choice. */
  children?: ReactNode
}) => (
  <div className="py-[13px]">
    <div className="flex flex-col gap-1.5 sm:flex-row sm:items-start sm:justify-between sm:gap-6">
      <div className="flex min-w-0 flex-col">
        <span className="font-medium">{title}</span>
        {detail && <span className="text-xs text-muted-foreground">{detail}</span>}
      </div>
      {control && (
        <div className={cn('flex shrink-0 sm:justify-end', wide ? 'w-full sm:w-60' : 'sm:pt-0.5')}>
          {control}
        </div>
      )}
    </div>
    {children}
  </div>
)

/** Setting rows in a container, 14px in from its sides. */
export const SettingRows = ({ children }: { children: ReactNode }) => (
  <div className={cn(CONTAINER, 'px-3.5 py-1')}>{children}</div>
)

/** A section heading: 15px medium, and at most a faint hint on its right. */
export const SectionHeading = ({ title, hint }: { title: string; hint?: ReactNode }) => (
  <div className="mb-3 flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
    <h2 className="text-[15px] font-medium leading-6">{title}</h2>
    {hint && <span className="text-xs text-faint-foreground">{hint}</span>}
  </div>
)
