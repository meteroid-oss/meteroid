import { cn } from '@md/ui'

import { SECTION_TITLE } from '@/features/pricing/lines/editorStyles'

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
  /** None: the section starts on its fields. */
  title?: ReactNode
  /** Kept for the callers: a section's title stands alone, nothing under it. */
  description?: ReactNode
  /** Right of the title: a switch or a select bound to the section. */
  aside?: ReactNode
  className?: string
  children: ReactNode
}

/** One block of the quote form: a flat band with a 15px title, divided from the next by a line. */
export const EditorSection = ({ id, title, aside, className, children }: EditorSectionProps) => (
  <section
    id={id}
    aria-labelledby={`${id}-title`}
    className={cn(
      'flex scroll-mt-[4.5rem] flex-col gap-3 border-b-[0.5px] border-foreground/13 py-8 first:pt-8 last:border-b-0',
      className
    )}
  >
    {(title || aside) && (
      <div className="flex items-center justify-between gap-4">
        <h2 id={`${id}-title`} className={cn(SECTION_TITLE, 'min-w-0 flex-1')}>
          {title}
        </h2>
        {aside && <div className="flex shrink-0 items-center gap-2 pt-0.5">{aside}</div>}
      </div>
    )}
    {children}
  </section>
)
