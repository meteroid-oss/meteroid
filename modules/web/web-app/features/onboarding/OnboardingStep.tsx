import { cn } from '@md/ui'

import type { ReactNode } from 'react'

/**
 * One onboarding step in the layout's centred column: an optional label (Final step), the title
 * and what the step is for, centred under the step's scene, then its fields, its actions, and a
 * quiet line under them (Back).
 */
export const OnboardingStep = ({
  eyebrow,
  footer,
  title,
  description,
  children,
  actions,
  className,
}: {
  eyebrow?: ReactNode
  footer?: ReactNode
  title: ReactNode
  description?: ReactNode
  children?: ReactNode
  actions?: ReactNode
  className?: string
}) => (
  <div className={cn('flex w-full flex-col', className)}>
    <div className="flex flex-col items-center text-center">
      {eyebrow && <div className="mb-3">{eyebrow}</div>}
      <h1 className="font-display text-[22px] font-medium leading-tight tracking-[-0.2px] text-foreground">
        {title}
      </h1>
      {description && (
        <p className="mt-2 max-w-[340px] text-[13px] leading-[19px] text-muted-foreground">
          {description}
        </p>
      )}
    </div>
    {children && <div className="mt-8 flex flex-col gap-4">{children}</div>}
    {actions && <div className="mt-8 flex flex-col gap-2">{actions}</div>}
    {/* Back and the like: under the actions, out of the way of the step itself. */}
    {footer && <div className="mt-3 flex justify-center">{footer}</div>}
  </div>
)
