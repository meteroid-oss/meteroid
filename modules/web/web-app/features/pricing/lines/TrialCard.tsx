import {
  Button,
  Input,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Tabs,
  TabsList,
  TabsTrigger,
  cn,
} from '@md/ui'
import { Plus, X } from 'lucide-react'
import { useState } from 'react'

import { THIS_PLAN } from '@/features/plans/trial/trialTerms'
import { Connector } from '@/features/pricing/lines/Island'
import { ADD_BUTTON, CONTAINER } from '@/features/pricing/lines/editorStyles'
import { DECIDE_AT_THE_END } from '@/features/quotes/quoteTrial'

import type { ReactNode } from 'react'

/** A trial as the editor holds it: none, the plan's (or the offer's), or one of its own. */
export interface TrialDraft {
  mode: 'none' | 'plan' | 'custom'
  days?: number
  /** An end date in place of days (a subscription's own trial, set before). */
  until?: Date
  /** THIS_PLAN, or the plan whose features it gives. */
  featuresOf?: string
  /** What it does at its end (a quote's own trial). */
  atEnd?: 'convert' | 'manual'
}

/** The plan's trial (or the chosen offer's): what a trial starts from, and goes back to. */
export interface BaseTrial {
  days: number
  /** THIS_PLAN, or the plan whose features it gives. */
  featuresOf?: string
  /** Whose it is, in words: "From the Growth plan". */
  source: string
}

const daysLabel = (n: number) => `${n} ${n === 1 ? 'day' : 'days'}`

/**
 * The trial set to `days`, `featuresOf` and `atEnd`: the plan's again when it matches it, else one
 * of its own.
 */
export const trialFrom = (
  base: BaseTrial | undefined,
  next: { days: number; featuresOf: string; atEnd: 'convert' | 'manual' }
): TrialDraft =>
  base &&
  next.days === base.days &&
  next.featuresOf === (base.featuresOf ?? THIS_PLAN) &&
  next.atEnd === 'convert'
    ? { mode: 'plan' }
    : { mode: 'custom', days: next.days, featuresOf: next.featuresOf, atEnd: next.atEnd }

/** "+ Free trial", beside the section's title while there is none: the plan's, or 14 days. */
export const AddTrialButton = ({
  base,
  onChange,
}: {
  base?: BaseTrial
  onChange: (next: TrialDraft) => void
}) => (
  <Button
    type="button"
    variant="secondary"
    size="sm"
    hasIcon
    className={cn('h-7 pl-1.5 pr-2.5', ADD_BUTTON)}
    onClick={() =>
      onChange(base ? { mode: 'plan' } : { mode: 'custom', days: 14, featuresOf: THIS_PLAN })
    }
  >
    <Plus size={14} />
    Free trial
  </Button>
)

interface TrialCardProps {
  value: TrialDraft
  onChange: (next: TrialDraft) => void
  /** The plan's trial (or the chosen offer's), when it has one. */
  base?: BaseTrial
  /** How long it lasts, in words ("14 days", "until Jan 3, 2027"). */
  length: string
  /** Its days, for the editor. */
  days: number
  /** The plans whose features a trial of its own can give, besides this one. */
  featurePlans: { value: string; label: string }[]
  /** The name of the plan sold, for "Growth features". */
  planName?: string
  /** What is sold: "Added for this subscription". */
  subject: 'subscription' | 'quote'
  /** Its own trial says what happens at its end (a quote). */
  allowAtEnd?: boolean
  /** Under it, when billing starts: "Dec 15", "after 14 days". */
  billingStarts?: ReactNode
  /** Opens the subject's own editor of its trial in place of the length's popover. */
  onEdit?: () => void
  /** What its end does, after whose it is: "cancels at the end". */
  note?: string
}

/**
 * The free trial before the first phase, in one line: its length (opening its editor), whose it
 * is, and × to remove it. Under it, when billing starts.
 */
export const TrialCard = ({
  value,
  onChange,
  base,
  length,
  days,
  featurePlans,
  planName,
  subject,
  allowAtEnd = false,
  billingStarts,
  onEdit,
  note,
}: TrialCardProps) => {
  const [open, setOpen] = useState(false)
  if (value.mode === 'none') return null
  const own = value.mode === 'custom'
  const featuresOf = own ? (value.featuresOf ?? THIS_PLAN) : (base?.featuresOf ?? THIS_PLAN)
  const featuresName =
    featuresOf !== THIS_PLAN ? featurePlans.find(p => p.value === featuresOf)?.label : undefined
  const source = [
    !own ? base?.source : base ? `Changed for this ${subject}` : `Added for this ${subject}`,
    featuresName ? `${featuresName} features` : undefined,
    own && value.atEnd === 'manual' ? 'you decide at the end' : undefined,
    note,
  ]
    .filter(Boolean)
    .join(' · ')

  return (
    <div className="flex flex-col">
      <div className={cn(CONTAINER, 'flex items-center gap-2.5 py-2.5 pl-4 pr-2')}>
        <span className="text-sm font-medium text-foreground">Free trial</span>
        {onEdit ? (
          <button
            type="button"
            aria-label="Edit the free trial"
            className={LENGTH_CHIP}
            onClick={onEdit}
          >
            {length}
          </button>
        ) : (
          <Popover open={open} onOpenChange={setOpen}>
            <PopoverTrigger asChild>
              <button type="button" aria-label="Edit the free trial" className={LENGTH_CHIP}>
                {length}
              </button>
            </PopoverTrigger>
            <PopoverContent align="start" className="w-[300px] p-3">
              <TrialEditor
                days={days}
                featuresOf={featuresOf}
                atEnd={own ? (value.atEnd ?? 'convert') : 'convert'}
                base={base}
                changed={own}
                featurePlans={featurePlans}
                planName={planName}
                allowAtEnd={allowAtEnd}
                onApply={next => {
                  onChange(trialFrom(base, next))
                  setOpen(false)
                }}
                onReset={() => {
                  onChange({ mode: 'plan' })
                  setOpen(false)
                }}
                onCancel={() => setOpen(false)}
              />
            </PopoverContent>
          </Popover>
        )}
        <span className="min-w-0 truncate text-xs text-muted-foreground">{source}</span>
        <button
          type="button"
          aria-label="Remove the free trial"
          title="Remove the free trial"
          onClick={() => onChange({ mode: 'none' })}
          className="ml-auto flex size-7 shrink-0 items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-foreground/[0.06] hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >
          <X size={14} />
        </button>
      </div>
      {billingStarts && (
        <Connector>
          Billing starts <b>{billingStarts}</b>
        </Connector>
      )}
    </div>
  )
}

const FIELD_LABEL = 'text-xs text-muted-foreground'

const LENGTH_CHIP =
  'inline-flex h-5 items-center rounded-[4px] bg-tag-info-bg/70 px-1.5 text-[11.5px] text-tag-info transition-[filter] hover:brightness-125 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'

const TrialEditor = ({
  days,
  featuresOf,
  atEnd,
  base,
  changed,
  featurePlans,
  planName,
  allowAtEnd,
  onApply,
  onReset,
  onCancel,
}: {
  days: number
  featuresOf: string
  atEnd: 'convert' | 'manual'
  base?: BaseTrial
  /** Its own, unlike the plan's: Reset goes back to it. */
  changed: boolean
  featurePlans: { value: string; label: string }[]
  planName?: string
  allowAtEnd: boolean
  onApply: (next: { days: number; featuresOf: string; atEnd: 'convert' | 'manual' }) => void
  onReset: () => void
  onCancel: () => void
}) => {
  const [draft, setDraft] = useState({ days: String(days), featuresOf, atEnd })
  const length = Number(draft.days)
  const invalid = !Number.isInteger(length) || length < 1

  return (
    <form
      className="flex flex-col gap-3"
      onSubmit={e => {
        // In a portal, but React bubbles the submit to the page's own form.
        e.preventDefault()
        e.stopPropagation()
        if (!invalid) onApply({ days: length, featuresOf: draft.featuresOf, atEnd: draft.atEnd })
      }}
    >
      <div className="text-[13px] font-medium text-foreground">Free trial</div>
      <label className="flex flex-col gap-1">
        <span className={FIELD_LABEL}>Length</span>
        <div className="relative">
          <Input
            inputMode="numeric"
            autoFocus
            value={draft.days}
            onChange={e => setDraft(prev => ({ ...prev, days: e.target.value }))}
            aria-invalid={invalid}
            className="h-8 pr-11"
          />
          <span className="pointer-events-none absolute right-2.5 top-1/2 -translate-y-1/2 text-xs text-muted-foreground">
            days
          </span>
        </div>
      </label>
      <div className="flex flex-col gap-1">
        <span className={FIELD_LABEL}>Features</span>
        <Select
          value={draft.featuresOf}
          onValueChange={value => setDraft(prev => ({ ...prev, featuresOf: value }))}
        >
          <SelectTrigger className="h-8">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={THIS_PLAN}>
              {planName ? `${planName} features` : 'This plan’s features'}
            </SelectItem>
            {featurePlans.map(plan => (
              <SelectItem key={plan.value} value={plan.value}>
                {plan.label} features
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      {allowAtEnd && (
        <div className="flex flex-col gap-1">
          <span className={FIELD_LABEL}>At the end</span>
          <Tabs
            value={draft.atEnd}
            onValueChange={value =>
              setDraft(prev => ({ ...prev, atEnd: value as 'convert' | 'manual' }))
            }
          >
            <TabsList variant="field" aria-label="At the end" className="w-full">
              <TabsTrigger value="convert">Convert</TabsTrigger>
              <TabsTrigger value="manual">{DECIDE_AT_THE_END}</TabsTrigger>
            </TabsList>
          </Tabs>
        </div>
      )}
      <div className="flex justify-end gap-2 pt-1">
        {base && changed && (
          <Button type="button" variant="ghost" size="sm" className="mr-auto" onClick={onReset}>
            Reset
          </Button>
        )}
        <Button type="button" variant="ghost" size="sm" onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" variant="secondary" size="sm" disabled={invalid}>
          Apply
        </Button>
      </div>
    </form>
  )
}

export { daysLabel }
