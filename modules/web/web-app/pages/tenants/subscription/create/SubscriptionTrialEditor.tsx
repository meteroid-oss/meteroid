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
  Tabs,
  TabsList,
  TabsTrigger,
} from '@md/ui'
import { differenceInCalendarDays } from 'date-fns'
import { useMemo } from 'react'
import { useWatch } from 'react-hook-form'

import { TrialTermsFields } from '@/features/plans/trial/TrialTermsFields'
import { SAME_OPTION, trialTermsShape } from '@/features/plans/trial/trialTerms'
import { useZodForm } from '@/hooks/useZodForm'

import { ownTrialSchema } from './trial'

import type { OwnTrial, OwnTrialForm, TrialEnd } from './trial'

const endOf = (form: OwnTrialForm): TrialEnd => ({
  atEnd: form.atEnd,
  atEndPlanVersionId: form.atEndPlanVersionId,
  atEndOption: form.atEndOption,
  withoutCard: form.withoutCard,
  withoutCardPlanVersionId: form.withoutCardPlanVersionId,
  withoutCardOption: form.withoutCardOption,
})

/** The trial as the plan editor sets it, applied to this subscription only. */
export const SubscriptionTrialEditor = ({
  value,
  isFreePlan,
  planId,
  startDate,
  canReset,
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
  onApply: (trial: OwnTrial) => void
  onReset: () => void
  onClose: () => void
}) => {
  const schema = useMemo(() => ownTrialSchema(startDate), [startDate])
  const methods = useZodForm({
    schema,
    defaultValues: {
      days: value.days,
      length: value.until && startDate ? 'until' : 'days',
      until: value.until,
      featuresOf: value.featuresOf,
      card: 'required',
      ...value.end,
      atEndOption: value.end.atEndOption ?? SAME_OPTION,
      withoutCardOption: value.end.withoutCardOption ?? SAME_OPTION,
    },
    mode: 'onChange',
  })
  const length = useWatch({ control: methods.control, name: 'length' })

  return (
    <SidePanel
      open
      onOpenChange={open => !open && onClose()}
      size="md"
      dirty={methods.formState.isDirty}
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
              })
            })(event)
          }}
          className="flex min-h-0 w-full flex-1 flex-col"
        >
          <SidePanelHeader title="Free trial" />
          <SidePanelBody className="space-y-6 pt-5">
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
