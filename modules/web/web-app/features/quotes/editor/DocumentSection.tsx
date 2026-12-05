import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
  Switch,
  Textarea,
  cn,
  inlineLinkClassName,
} from '@md/ui'
import { MoreVertical, Plus } from 'lucide-react'

import { SortableGrip, SortableList } from '@/components/SortableList'
import { Slot } from '@/edition'
import { Island, IslandLabel, IslandRow } from '@/features/pricing/lines/Island'
import { CONTAINER, QUIET_BUTTON, ROW_MENU } from '@/features/pricing/lines/editorStyles'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import {
  canMoveSection,
  isBeforePricing,
  moveSection,
  readingOrder,
} from '@/features/quotes/editor/documentBlocks'
import { PlanLockChip } from '@/features/settings/components/PlanLockChip'
import { QuoteSectionPlacement } from '@/rpc/api/quotes/v1/models_pb'

import type { AttachmentState, QuoteV2State, SectionState } from '@/features/quotes/editor/quoteV2'
import type { Dispatch, SetStateAction } from 'react'

type DocumentRow = { kind: 'section'; section: SectionState; index: number } | { kind: 'pricing' }

interface DocumentSectionProps {
  sections: SectionState[]
  attachments: AttachmentState[]
  setV2: Dispatch<SetStateAction<QuoteV2State>>
  /** How the pricing reads on the document. */
  displayOptions?: QuoteV2State['displayOptions']
  /** The display options are in the plan. */
  lineEditing?: boolean
  /** What the pricing card reads from the Deal: "4 lines, 2 phases, and the terms". */
  pricingSummary?: string
  /** Back to the Deal, to change the pricing. */
  onEditPricing?: () => void
}

export const DocumentSection = ({
  sections,
  attachments,
  setV2,
  displayOptions,
  lineEditing = true,
  pricingSummary,
  onEditPricing,
}: DocumentSectionProps) => {
  const setDisplay = (patch: Partial<QuoteV2State['displayOptions']>) =>
    setV2(prev => ({ ...prev, displayOptions: { ...prev.displayOptions, ...patch } }))
  const ordered = readingOrder(sections)
  const beforeCount = ordered.filter(isBeforePricing).length
  // The rows of the sortable list: the sections in reading order, the pricing between them.
  const items: DocumentRow[] = [
    ...ordered
      .slice(0, beforeCount)
      .map((section, i) => ({ kind: 'section' as const, section, index: i })),
    { kind: 'pricing' as const },
    ...ordered
      .slice(beforeCount)
      .map((section, i) => ({ kind: 'section' as const, section, index: beforeCount + i })),
  ]
  // A new order: a section above the pricing prints before it, one below after it.
  const reorder = (next: DocumentRow[]) => {
    const at = next.findIndex(item => item.kind === 'pricing')
    setV2(prev => ({
      ...prev,
      sections: next.flatMap((item, i) =>
        item.kind === 'section'
          ? [
              {
                ...item.section,
                placement:
                  i < at
                    ? QuoteSectionPlacement.BEFORE_PRICING
                    : QuoteSectionPlacement.AFTER_PRICING,
              },
            ]
          : []
      ),
    }))
  }

  const setSections = (update: (list: SectionState[]) => SectionState[]) =>
    setV2(prev => ({ ...prev, sections: update(prev.sections) }))

  // Edits address the reading order; it's also the order the sections are saved in.
  const updateAt = (index: number, patch: Partial<SectionState>) =>
    setSections(list => readingOrder(list).map((s, i) => (i === index ? { ...s, ...patch } : s)))

  // A section as a card, always open: its title, its text in Markdown under it, its menu.
  const sectionBlock = (section: SectionState, index: number) => {
    const before = isBeforePricing(section)
    return (
      <div className={cn(CONTAINER, 'group/row relative flex items-start gap-2 p-3')}>
        <SortableGrip handle />
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          <Input
            value={section.title}
            onChange={e => updateAt(index, { title: e.target.value })}
            placeholder="Section title"
            aria-label="Section title"
            className="font-medium"
          />
          <Textarea
            value={section.body}
            onChange={e => updateAt(index, { body: e.target.value })}
            placeholder="Write in Markdown"
            aria-label={`${section.title || 'Section'} text`}
            rows={2}
            // Grows with its text, and can be dragged taller (or back) by its corner.
            className="min-h-[60px] resize-y [field-sizing:content]"
          />
        </div>
        <DropdownMenu modal={false}>
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              aria-label={`Options for ${section.title || 'the section'}`}
              className={cn(ROW_MENU, 'mt-0.5')}
            >
              <MoreVertical size={14} />
            </button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem
              onSelect={() =>
                updateAt(index, {
                  placement: before
                    ? QuoteSectionPlacement.AFTER_PRICING
                    : QuoteSectionPlacement.BEFORE_PRICING,
                })
              }
            >
              {before ? 'Move after the pricing' : 'Move before the pricing'}
            </DropdownMenuItem>
            <DropdownMenuItem
              disabled={!canMoveSection(sections, index, -1)}
              onSelect={() => setSections(list => moveSection(list, index, -1))}
            >
              Move up
            </DropdownMenuItem>
            <DropdownMenuItem
              disabled={!canMoveSection(sections, index, 1)}
              onSelect={() => setSections(list => moveSection(list, index, 1))}
            >
              Move down
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              className="text-destructive focus:text-destructive"
              onSelect={() => setSections(list => readingOrder(list).filter((_, i) => i !== index))}
            >
              Remove
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    )
  }

  return (
    // Spaced as Signing: the title, then its blocks 32px apart, each label 6px over its content.
    <EditorSection id="quote-document" title="Document">
      <div className="flex flex-col gap-8">
        {/* The document's sections in the order they print, the pricing where it sits. */}
        <div className="flex flex-col gap-1.5">
          <IslandLabel>Sections, in the order they print. Markdown is supported.</IslandLabel>
          {/* Dragged as the Storefront's ladder: a section lifts from its grip, the others step
              aside, and it settles into place. The pricing stays put; a section dropped above it
              prints before it. Alt + Arrow Up / Down moves the focused one. */}
          <SortableList
            items={items}
            getKey={item => (item.kind === 'pricing' ? 'pricing' : `section-${item.index}`)}
            getLabel={item =>
              item.kind === 'pricing' ? 'Pricing' : item.section.title || 'Untitled section'
            }
            isFixed={item => item.kind === 'pricing'}
            handle
            hint="Drag a section by its grip, or press Alt with the up or down arrow, to move it. Sections above Pricing print before it."
            onReorder={reorder}
            className="flex flex-col gap-2"
            renderItem={item =>
              item.kind === 'pricing' ? (
                <div className={cn(CONTAINER, 'flex items-center gap-3 px-3.5 py-3')}>
                  <div className="flex min-w-0 flex-1 flex-col">
                    <span className="text-[13px] font-medium text-foreground">Pricing</span>
                    <span className="truncate text-xs text-muted-foreground">
                      {pricingSummary
                        ? `From the Deal: ${pricingSummary}`
                        : 'The lines and totals, from the Deal'}
                    </span>
                  </div>
                  {onEditPricing && (
                    <button type="button" onClick={onEditPricing} className={inlineLinkClassName}>
                      Edit in Deal
                    </button>
                  )}
                </div>
              ) : (
                sectionBlock(item.section, item.index)
              )
            }
          />

          <div className="flex justify-center">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              hasIcon
              className={QUIET_BUTTON}
              onClick={() =>
                setSections(list => [
                  ...readingOrder(list),
                  { title: '', body: '', placement: QuoteSectionPlacement.AFTER_PRICING },
                ])
              }
            >
              <Plus size={14} />
              Add section
            </Button>
          </div>
        </div>

        {/* How the pricing reads on the document: with the rest of what the customer reads. */}
        {displayOptions && (
          <div className="flex flex-col gap-1.5">
            <IslandLabel>Pricing table</IslandLabel>
            <Island>
              {[
                {
                  key: 'showListPrice' as const,
                  label: 'Show list price',
                  hint: 'Beside discounted prices',
                },
                {
                  key: 'hideZeroLines' as const,
                  label: 'Hide free lines',
                  hint: 'Lines at zero stay off the document',
                },
              ].map(option => (
                <IslandRow
                  key={option.key}
                  title={
                    <span className="flex items-center gap-2">
                      {option.label}
                      {!lineEditing && <PlanLockChip />}
                    </span>
                  }
                  meta={option.hint}
                >
                  <Switch
                    aria-label={option.label}
                    checked={displayOptions[option.key]}
                    disabled={!lineEditing}
                    onCheckedChange={checked => setDisplay({ [option.key]: checked })}
                  />
                </IslandRow>
              ))}
            </Island>
          </div>
        )}

        <Slot
          name="quoteCreate.attachments"
          attachments={attachments}
          onAdd={attachment =>
            setV2(prev =>
              prev.attachments.some(a => a.id === attachment.id)
                ? prev
                : { ...prev, attachments: [...prev.attachments, attachment] }
            )
          }
          onRemove={id =>
            setV2(prev => ({ ...prev, attachments: prev.attachments.filter(a => a.id !== id) }))
          }
        />
      </div>
    </EditorSection>
  )
}
