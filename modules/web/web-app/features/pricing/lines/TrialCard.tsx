import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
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
import { CalendarClock, Gift, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { THIS_PLAN } from '@/features/plans/trial/trialTerms'
import { Choice } from '@/features/pricing/lines/DiscountMenu'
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

const ADD_TRIAL = cn('h-7 pl-1.5 pr-2.5', ADD_BUTTON)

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
    className={ADD_TRIAL}
    onClick={() =>
      onChange(base ? { mode: 'plan' } : { mode: 'custom', days: 14, featuresOf: THIS_PLAN })
    }
  >
    <Plus size={14} />
    Free trial
  </Button>
)

/** An offer a free trial can come from, with whatever else it gives. */
export interface TrialOfferChoice {
  key: string
  /** The plan's start offer, or one from the catalog. */
  group: 'plan' | 'catalog'
  name: string
  /** All it gives: "14-day trial · 20% off for 3 months". */
  detail: string
}

/**
 * "+ Free trial", beside the section's title while there is none: the plan's start offer, the
 * catalog's offers with a trial (each with all it gives), or a trial of its own.
 */
export const AddTrialMenu = ({
  planName,
  subject = 'subscription',
  offers,
  onPick,
  onCustom,
}: {
  planName?: string
  subject?: 'subscription' | 'quote'
  offers: TrialOfferChoice[]
  onPick: (key: string) => void
  onCustom: () => void
}) => {
  const button = (
    <Button
      type="button"
      variant="secondary"
      size="sm"
      hasIcon
      className={ADD_TRIAL}
      onClick={offers.length === 0 ? onCustom : undefined}
    >
      <Plus size={14} />
      Free trial
    </Button>
  )
  // No offer gives one: a trial of its own at once.
  if (offers.length === 0) return button
  const plans = offers.filter(o => o.group === 'plan')
  const catalog = offers.filter(o => o.group === 'catalog')
  const item = (o: TrialOfferChoice) => (
    <Choice
      key={o.key}
      icon={<Gift />}
      title={o.name}
      detail={o.detail}
      onSelect={() => onPick(o.key)}
    />
  )
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>{button}</DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-72">
        {plans.length > 0 && (
          <>
            <DropdownMenuLabel className={MENU_LABEL}>
              {planName ? `The ${planName} plan` : 'The plan'}
            </DropdownMenuLabel>
            {plans.map(item)}
          </>
        )}
        {catalog.length > 0 && (
          <>
            <DropdownMenuLabel className={MENU_LABEL}>
              {plans.length > 0 ? 'Other offers' : 'Offers'}
            </DropdownMenuLabel>
            {catalog.map(item)}
          </>
        )}
        <DropdownMenuSeparator />
        <Choice
          icon={<CalendarClock />}
          title="Custom trial…"
          detail={`Only for this ${subject}`}
          onSelect={onCustom}
        />
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

const MENU_LABEL = 'text-xs font-normal text-muted-foreground'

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
  /** The offer it comes with: its name, and what else it gives ("20% off for 3 months"). */
  offer?: { name: string; gives?: string }
  /** × takes off more than the trial: its offer. */
  onRemove?: () => void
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
  offer,
  onRemove,
}: TrialCardProps) => {
  const [open, setOpen] = useState(false)
  if (value.mode === 'none') return null
  const own = value.mode === 'custom'
  const featuresOf = own ? (value.featuresOf ?? THIS_PLAN) : (base?.featuresOf ?? THIS_PLAN)
  const featuresName =
    featuresOf !== THIS_PLAN ? featurePlans.find(p => p.value === featuresOf)?.label : undefined
  const source = [
    !own
      ? base?.source
      : base
        ? `${offer ? 'Trial changed' : 'Changed'} for this ${subject}`
        : `Added for this ${subject}`,
    featuresName ? `${featuresName} features` : undefined,
    own && value.atEnd === 'manual' ? 'you decide at the end' : undefined,
    note,
  ]
    .filter(Boolean)
    .join(' · ')

  return (
    <div className="flex flex-col">
      <div
        className={cn(
          CONTAINER,
          'relative flex items-center gap-2.5 py-2.5 pl-4 pr-2',
          'transition-colors hover:bg-foreground/[0.03]'
        )}
      >
        {/* The whole row opens its editor (its own, or the popover under it); × only removes. */}
        {onEdit ? (
          <button
            type="button"
            aria-label="Edit the free trial"
            className={ROW_BUTTON}
            onClick={onEdit}
          />
        ) : (
          <Popover open={open} onOpenChange={setOpen}>
            <PopoverTrigger asChild>
              <button type="button" aria-label="Edit the free trial" className={ROW_BUTTON} />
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
        <span className="text-sm font-medium text-foreground">{offer?.name ?? 'Free trial'}</span>
        <span className={LENGTH_TAG}>{length}</span>
        {offer?.gives && <span className={GIVES_TAG}>{offer.gives}</span>}
        <span className="min-w-0 truncate text-xs text-muted-foreground">{source}</span>
        <button
          type="button"
          aria-label={offer ? `Remove ${offer.name}` : 'Remove the free trial'}
          title={offer ? 'Remove the offer: its trial and all it gives' : 'Remove the free trial'}
          onClick={() => (onRemove ? onRemove() : onChange({ mode: 'none' }))}
          className="relative ml-auto flex size-7 shrink-0 items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-foreground/[0.06] hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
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

const ROW_BUTTON =
  'absolute inset-0 rounded-[inherit] focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'

const TAG = 'inline-flex h-5 shrink-0 items-center rounded-[4px] px-1.5 text-[11.5px]'
const LENGTH_TAG = cn(TAG, 'bg-tag-info-bg/70 text-tag-info')
const GIVES_TAG = cn(TAG, 'bg-tag-success-bg/70 text-tag-success')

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
