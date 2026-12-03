import { cn } from '@md/ui'
import { ReactNode } from 'react'

/**
 * The sections of a step, one after the other in the column: 32px apart, split by the redesign's
 * 0.5px rules (`border-foreground/[0.102]`).
 */
export const StepSections = ({ children }: { children: ReactNode }) => (
  <div className="flex flex-col [&>*+*]:border-t-[0.5px] [&>*+*]:border-foreground/[0.102] [&>*]:py-8 [&>*:first-child]:pt-0 [&>*:last-child]:pb-0">
    {children}
  </div>
)

/** One section of a step: its title, then its content. */
export const StepSection = ({
  title,
  description,
  actions,
  className,
  children,
}: {
  /** Omitted for a section that needs no header. */
  title?: ReactNode
  description?: ReactNode
  /** Right of the title, e.g. an Add button. */
  actions?: ReactNode
  className?: string
  children: ReactNode
}) => (
  <section className={cn('mt-unfold flex flex-col gap-4', className)}>
    {(title || actions) && (
      <div className="flex items-center justify-between gap-4">
        <div className="flex min-w-0 flex-col">
          {title && <h3 className="text-[13px] font-medium leading-5 text-foreground">{title}</h3>}
          {description && (
            <p className="text-[12.5px] leading-5 text-muted-foreground">{description}</p>
          )}
        </div>
        {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
      </div>
    )}
    {children}
  </section>
)

/** A group of settings: its rows apart by spacing, on the page itself, with no box around them. */
export const SettingsPanel = ({
  children,
  className,
}: {
  children: ReactNode
  className?: string
}) => <div className={cn('-my-3', className)}>{children}</div>

/** A rule between groups of rows. */
export const SettingsDivider = () => (
  <div aria-hidden className="my-1 border-t-[0.5px] border-foreground/[0.07]" />
)

/**
 * One setting: what it is and what it does on the left, its control on the right. `stacked` puts
 * a wide control (cards, a note) under the text instead.
 */
export const SettingRow = ({
  label,
  description,
  htmlFor,
  stacked = false,
  children,
}: {
  label: ReactNode
  description?: ReactNode
  /** The control the label names, when it is a single field. */
  htmlFor?: string
  stacked?: boolean
  children: ReactNode
}) => (
  <div
    className={cn(
      'flex gap-3 py-3',
      stacked ? 'flex-col' : 'flex-col sm:flex-row sm:items-start sm:justify-between sm:gap-8'
    )}
  >
    <div className="flex min-w-0 flex-col gap-0.5 sm:pt-1.5">
      <label htmlFor={htmlFor} className="text-[13px] font-medium text-foreground">
        {label}
      </label>
      {description && (
        <div className="text-[12.5px] leading-5 text-muted-foreground">{description}</div>
      )}
    </div>
    <div className={cn('min-w-0', !stacked && 'sm:w-[260px] sm:shrink-0')}>{children}</div>
  </div>
)

/** A switch's row: the switch sits level with the label. */
export const SettingSwitchRow = ({
  label,
  description,
  control,
}: {
  label: ReactNode
  description?: ReactNode
  control: ReactNode
}) => (
  <div className="flex items-start justify-between gap-8 py-3">
    <div className="flex min-w-0 flex-col gap-0.5">
      <div className="text-[13px] font-medium text-foreground">{label}</div>
      {description && (
        <div className="text-[12.5px] leading-5 text-muted-foreground">{description}</div>
      )}
    </div>
    <div className="shrink-0 pt-0.5">{control}</div>
  </div>
)
