import { cn } from '@md/ui'

import type { QuoteSectionId } from '@/features/quotes/editor/editorSections'
import type { ReactNode } from 'react'

interface EditorSectionProps {
  /** The anchor: a section of the editor's navigation, or a block shown only with some plans. */
  id:
    | QuoteSectionId
    | 'quote-subscribed-for'
    | 'quote-entitlements'
    | 'quote-discounts'
    | 'quote-before-saving'
  title: ReactNode
  /** Under the title: what the section is for, in a line. */
  description?: ReactNode
  /** Right of the title: a switch or a select bound to the section. */
  aside?: ReactNode
  className?: string
  children: ReactNode
}

/** One block of the quote form: a flat band with an 18px title, divided from the next by a line. */
export const EditorSection = ({
  id,
  title,
  description,
  aside,
  className,
  children,
}: EditorSectionProps) => (
  <section
    id={id}
    aria-labelledby={`${id}-title`}
    className={cn(
      'flex scroll-mt-[4.5rem] flex-col gap-5 border-b border-border py-8 first:pt-10 last:border-b-0',
      className
    )}
  >
    <div className="flex items-start justify-between gap-4">
      <div className="flex min-w-0 flex-1 flex-col gap-1.5">
        <h2 id={`${id}-title`} className="text-[18px] font-medium leading-7 text-foreground">
          {title}
        </h2>
        {description && <p className="text-[13px] text-muted-foreground">{description}</p>}
      </div>
      {aside && <div className="flex shrink-0 items-center gap-2 pt-0.5">{aside}</div>}
    </div>
    {children}
  </section>
)
