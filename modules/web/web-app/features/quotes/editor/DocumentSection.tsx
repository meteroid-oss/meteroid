import {
  Badge,
  Button,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  Input,
  Label,
  Textarea,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@md/ui'
import { ArrowDown, ArrowUp, ChevronRight, Lock, Plus, Trash2 } from 'lucide-react'

import { RowActionButton } from '@/components/RowActionButton'
import { FIELD_LABEL } from '@/components/form/fieldStyles'
import { Slot } from '@/edition'
import { FrameFooter, framedList } from '@/features/customers/cards/ContainedTableSection'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import {
  canMoveSection,
  isBeforePricing,
  moveSection,
  readingOrder,
} from '@/features/quotes/editor/documentBlocks'
import { QuoteSectionPlacement } from '@/rpc/api/quotes/v1/models_pb'

import type { AttachmentState, QuoteV2State, SectionState } from '@/features/quotes/editor/quoteV2'
import type { Dispatch, ReactNode, SetStateAction } from 'react'

const summary = (text: string | undefined) => {
  const trimmed = text?.trim() ?? ''
  if (!trimmed) return 'Empty'
  return trimmed.length > 80 ? `${trimmed.slice(0, 80)}…` : trimmed
}

interface BlockProps {
  title: ReactNode
  kind?: string
  preview: string
  defaultOpen: boolean
  controls?: ReactNode
  children: ReactNode
}

// A section of the document as a row of the framed list: its title, kind and a preview; opened,
// its fields under it.
const Block = ({ title, kind, preview, defaultOpen, controls, children }: BlockProps) => (
  <Collapsible defaultOpen={defaultOpen}>
    <div className="flex items-center gap-2 px-4 py-2.5">
      <CollapsibleTrigger className="group flex min-w-0 flex-1 items-center gap-2 text-left">
        <ChevronRight className="h-4 w-4 shrink-0 text-muted-foreground transition-transform group-data-[state=open]:rotate-90" />
        <span className="truncate text-sm font-medium text-foreground">{title}</span>
        {kind && (
          <Badge variant="secondary" size="sm" className="shrink-0 font-normal">
            {kind}
          </Badge>
        )}
        <span className="truncate text-[13px] text-muted-foreground group-data-[state=open]:hidden">
          {preview}
        </span>
      </CollapsibleTrigger>
      {controls}
    </div>
    <CollapsibleContent className="flex flex-col gap-3 border-t border-foreground/12 px-4 py-3">
      {children}
    </CollapsibleContent>
  </Collapsible>
)

/** A row action with its name in a tooltip. */
const RowAction = ({
  label,
  onClick,
  disabled,
  destructive,
  children,
}: {
  label: string
  onClick: () => void
  disabled?: boolean
  destructive?: boolean
  children: ReactNode
}) => (
  <Tooltip>
    <TooltipTrigger asChild>
      <RowActionButton
        aria-label={label}
        onClick={onClick}
        disabled={disabled}
        destructive={destructive}
      >
        {children}
      </RowActionButton>
    </TooltipTrigger>
    <TooltipContent>{label}</TooltipContent>
  </Tooltip>
)

interface DocumentSectionProps {
  sections: SectionState[]
  attachments: AttachmentState[]
  setV2: Dispatch<SetStateAction<QuoteV2State>>
}

export const DocumentSection = ({ sections, attachments, setV2 }: DocumentSectionProps) => {
  const ordered = readingOrder(sections)
  const beforeCount = ordered.filter(isBeforePricing).length

  const setSections = (update: (list: SectionState[]) => SectionState[]) =>
    setV2(prev => ({ ...prev, sections: update(prev.sections) }))

  // Edits address the reading order; it's also the order the sections are saved in.
  const updateAt = (index: number, patch: Partial<SectionState>) =>
    setSections(list => readingOrder(list).map((s, i) => (i === index ? { ...s, ...patch } : s)))

  const sectionBlock = (section: SectionState, index: number) => (
    <Block
      key={index}
      title={section.title.trim() || 'Untitled section'}
      kind="Markdown"
      preview={summary(section.body)}
      defaultOpen={!section.body.trim()}
      controls={
        <div className="flex shrink-0 items-center gap-1">
          <RowAction
            label="Move up"
            disabled={!canMoveSection(sections, index, -1)}
            onClick={() => setSections(list => moveSection(list, index, -1))}
          >
            <ArrowUp />
          </RowAction>
          <RowAction
            label="Move down"
            disabled={!canMoveSection(sections, index, 1)}
            onClick={() => setSections(list => moveSection(list, index, 1))}
          >
            <ArrowDown />
          </RowAction>
          <RowAction
            label="Remove section"
            destructive
            onClick={() => setSections(list => readingOrder(list).filter((_, i) => i !== index))}
          >
            <Trash2 />
          </RowAction>
        </div>
      }
    >
      <div className="flex flex-col gap-1">
        <Label htmlFor={`quoteSection-${index}-title`} className={FIELD_LABEL}>
          Title
        </Label>
        <Input
          id={`quoteSection-${index}-title`}
          value={section.title}
          onChange={e => updateAt(index, { title: e.target.value })}
          placeholder="e.g. Scope of work"
        />
      </div>
      <div className="flex flex-col gap-1">
        <Label htmlFor={`quoteSection-${index}-body`} className={FIELD_LABEL}>
          Content
        </Label>
        <Textarea
          id={`quoteSection-${index}-body`}
          value={section.body}
          onChange={e => updateAt(index, { body: e.target.value })}
          placeholder="Write in Markdown"
          rows={5}
        />
      </div>
    </Block>
  )

  return (
    <EditorSection id="quote-document" title="Document">
      <div className="flex flex-col gap-4">
        {/* The document's sections in reading order, pricing where it sits among them. */}
        <div className={framedList}>
          {ordered.slice(0, beforeCount).map((section, i) => sectionBlock(section, i))}

          <div className="flex items-center gap-2 px-4 py-2.5">
            <span
              aria-hidden
              className="inline-flex size-6 shrink-0 items-center justify-center rounded-md border border-foreground/12 bg-foreground/[0.06] text-muted-foreground [&_svg]:size-3.5"
            >
              <Lock />
            </span>
            <span className="text-sm font-medium text-foreground">Pricing</span>
            <span className="truncate text-[13px] text-muted-foreground">
              The line items and totals. Sections sit before or after it.
            </span>
          </div>

          {ordered.slice(beforeCount).map((section, i) => sectionBlock(section, beforeCount + i))}

          <FrameFooter>
            <Button
              type="button"
              variant="secondary"
              size="sm"
              hasIcon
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
          </FrameFooter>
        </div>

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
