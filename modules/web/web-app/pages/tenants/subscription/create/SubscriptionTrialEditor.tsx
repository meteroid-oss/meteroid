import {
  Button,
  DateFormField,
  Form,
  InputFormField,
  Label,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Tabs,
  TabsList,
  TabsTrigger,
} from '@md/ui'
import { differenceInCalendarDays } from 'date-fns'
import { useMemo, useState } from 'react'
import { useWatch } from 'react-hook-form'

import { TrialTermsFields } from '@/features/plans/trial/TrialTermsFields'
import { SAME_OPTION, trialTermsShape } from '@/features/plans/trial/trialTerms'
import { useZodForm } from '@/hooks/useZodForm'

import { ownTrialSchema, sourceTrial } from './trial'

import type { OwnTrial, OwnTrialForm, TrialEnd, TrialSource } from './trial'

const endOf = (form: OwnTrialForm): TrialEnd => ({
  atEnd: form.atEnd,
  atEndPlanVersionId: form.atEndPlanVersionId,
  atEndOption: form.atEndOption,
  withoutCard: form.withoutCard,
  withoutCardPlanVersionId: form.withoutCardPlanVersionId,
  withoutCardOption: form.withoutCardOption,
})

/** The form's values for `value`, lasting until a date only once the start is one. */
const formOf = (value: OwnTrial, startDate?: Date) => ({
  days: value.days,
  length: (value.until && startDate ? 'until' : 'days') as 'days' | 'until',
  until: value.until,
  featuresOf: value.featuresOf,
  card: 'required' as const,
  ...value.end,
  atEndOption: value.end.atEndOption ?? SAME_OPTION,
  withoutCardOption: value.end.withoutCardOption ?? SAME_OPTION,
})

/** A trial of its own: no offer. */
const CUSTOM = 'custom'

/**
 * The trial as the plan editor sets it, applied to this subscription only. "From" picks where it
 * comes from: the plan's start offer, a catalog offer (with all it gives) or its own.
 */
export const SubscriptionTrialEditor = ({
  value,
  isFreePlan,
  planId,
  startDate,
  canReset,
  sources = [],
  source: current = CUSTOM,
  planName,
  onApply,
  onReset,
  onClose,
}: {
  value: OwnTrial
  isFreePlan: boolean
  planId?: string
  /** The start, once a date: the trial can then end on a date after it. */
  startDate?: Date
  /** It differs from the start offer's trial: Reset goes back to it. */
  canReset: boolean
  /** The offers it can come from instead. */
  sources?: TrialSource[]
  /** Where it comes from now: a source's key, or `custom`. */
  source?: string
  planName?: string
  /** The trial, from the source picked (a key, or `custom`). */
  onApply: (trial: OwnTrial, source: string) => void
  onReset: () => void
  onClose: () => void
}) => {
  const schema = useMemo(() => ownTrialSchema(startDate), [startDate])
  const methods = useZodForm({ schema, defaultValues: formOf(value, startDate), mode: 'onChange' })
  const length = useWatch({ control: methods.control, name: 'length' })
  const [source, setSource] = useState(current)
  const plan = sources.find(s => s.group === 'plan')
  const catalog = sources.filter(s => s.group === 'catalog')
  const picked = sources.find(s => s.key === source)
  const from = source === CUSTOM ? CUSTOM : picked?.group === 'plan' ? 'plan' : 'offer'
  // An offer picked brings its trial; a trial of its own starts from the one shown.
  const pick = (key: string) => {
    setSource(key)
    const next = sources.find(s => s.key === key)
    if (next)
      methods.reset(formOf({ ...sourceTrial(next), until: undefined }, startDate), {
        keepDefaultValues: true,
      })
  }

  return (
    <SidePanel
      open
      onOpenChange={open => !open && onClose()}
      size="md"
      dirty={methods.formState.isDirty || source !== current}
    >
      <Form {...methods}>
        <form
          onSubmit={event => {
            // In a portal, but React bubbles the submit to the subscription's own form.
            event.stopPropagation()
            void methods.handleSubmit(form => {
              const until = form.length === 'until' ? form.until : undefined
              onApply({
                days:
                  until && startDate
                    ? differenceInCalendarDays(until, startDate)
                    : trialTermsShape.days.parse(form.days),
                until,
                featuresOf: form.featuresOf,
                end: endOf(form),
              }, source)
            })(event)
          }}
          className="flex min-h-0 w-full flex-1 flex-col"
        >
          <SidePanelHeader title="Free trial" />
          <SidePanelBody className="space-y-6 pt-5">
            {sources.length > 0 && (
              <div className="space-y-3">
                <div className="space-y-1.5">
                  <Label>From</Label>
                  <Tabs
                    value={from}
                    onValueChange={next =>
                      pick(
                        next === 'plan'
                          ? (plan?.key ?? CUSTOM)
                          : next === 'offer'
                            ? (catalog[0]?.key ?? CUSTOM)
                            : CUSTOM
                      )
                    }
                  >
                    <TabsList variant="field" aria-label="From" className="w-full">
                      {plan && <TabsTrigger value="plan">Plan</TabsTrigger>}
                      {catalog.length > 0 && <TabsTrigger value="offer">Offer</TabsTrigger>}
                      <TabsTrigger value={CUSTOM}>Custom</TabsTrigger>
                    </TabsList>
                  </Tabs>
                </div>
                {from === 'offer' && (
                  <div className="space-y-1.5">
                    <Label>Offer</Label>
                    <Select value={source} onValueChange={pick}>
                      <SelectTrigger aria-label="Offer">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {catalog.map(s => (
                          <SelectItem key={s.key} value={s.key}>
                            {s.name}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>
                )}
                <p className="text-xs text-muted-foreground">
                  {picked
                    ? `${from === 'plan' ? `${picked.name}, the ${planName ? `${planName} plan` : 'plan'}’s start offer: ` : ''}${picked.detail}.`
                    : 'Only for this subscription, without an offer.'}
                </p>
              </div>
            )}
            <div className="space-y-3">
              {startDate && (
                <div className="space-y-1.5">
                  <Label>Length</Label>
                  <Tabs
                    value={length}
                    onValueChange={next =>
                      methods.setValue('length', next as 'days' | 'until', {
                        shouldDirty: true,
                        shouldValidate: true,
                      })
                    }
                  >
                    <TabsList variant="field" aria-label="Length" className="w-full">
                      <TabsTrigger value="days">Days</TabsTrigger>
                      <TabsTrigger value="until">End date</TabsTrigger>
                    </TabsList>
                  </Tabs>
                </div>
              )}
              {length === 'until' && startDate ? (
                <DateFormField control={methods.control} name="until" label="Until" />
              ) : (
                <InputFormField
                  control={methods.control}
                  name="days"
                  label={startDate ? 'Days' : 'Length'}
                  type="number"
                  inputMode="numeric"
                  min={1}
                  max={3650}
                  step={1}
                  rightText="days"
                />
              )}
            </div>
            <TrialTermsFields
              control={methods.control}
              isFreePlan={isFreePlan}
              currentPlanId={planId}
              withCard={false}
              withDays={false}
            />
          </SidePanelBody>
          <SidePanelFooter
            start={
              canReset && (
                <Button type="button" variant="ghost" size="sm" onClick={onReset}>
                  Reset
                </Button>
              )
            }
          >
            <SidePanelCancel />
            <Button type="submit" variant="primary" size="sm" data-panel-primary>
              Apply
            </Button>
          </SidePanelFooter>
        </form>
      </Form>
    </SidePanel>
  )
}
