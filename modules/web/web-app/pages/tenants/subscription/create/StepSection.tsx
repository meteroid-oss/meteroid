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

/** One section of a step: its title and what it is for, then its content. */
export const StepSection = ({
  title,
  description,
  actions,
  className,
  children,
}: {
  /** Omitted for a step's opening fields, under the page's own title. */
  title?: ReactNode
  description?: ReactNode
  /** Right of the title, e.g. an Add button. */
  actions?: ReactNode
  className?: string
  children: ReactNode
}) => (
  <section className={cn('mt-unfold flex flex-col gap-5', className)}>
    {(title || actions) && (
      <div className="flex items-start justify-between gap-4">
        <div className="flex flex-col gap-1">
          {title && <h3 className="text-base font-medium leading-6 text-foreground">{title}</h3>}
          {description && <p className="text-[13px] text-muted-foreground">{description}</p>}
        </div>
        {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
      </div>
    )}
    {children}
  </section>
)
