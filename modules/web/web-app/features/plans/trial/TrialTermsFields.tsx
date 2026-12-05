import { InputFormField, SelectFormField, SelectItem, cn } from '@md/ui'
import { useEffect, useRef } from 'react'
import { useController, useWatch } from 'react-hook-form'

import { ChoiceCardsFormField } from '@/components/form'
import { billsNothing } from '@/features/plans/storefront/planPrice'
import { entitlementCodes, useEntitlement } from '@/hooks/useEntitlement'
import { useQuery } from '@/lib/connectrpc'
import { PlanType } from '@/rpc/api/plans/v1/models_pb'
import { listPlans } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'

import { SAME_OPTION, THIS_PLAN } from './trialTerms'

import type { AtEnd, OptionNamer, PlanNamer, TrialTermsForm, WithoutCard } from './trialTerms'
import type { ChoiceCardOption } from '@/components/form'
import type { Control, FieldValues } from 'react-hook-form'

interface PlanOption {
  value: string
  label: string
}

/** The plans a trial can give the features of, and switch to at its end (free ones in Core). */
export const useTrialPlans = (currentPlanId?: string) => {
  const plans = useQuery(listPlans, {}).data?.plans ?? []
  const paidSwitch = useEntitlement(entitlementCodes.OFFERS)
  const planName: PlanNamer = id =>
    id ? plans.find(p => p.id === id || p.activeVersion?.id === id)?.name : undefined
  // The options a switch to a version can name: its plan's active version's, shown and sold;
  // none known for a version no plan has active.
  const switchOptions = (planVersionId?: string): PlanOption[] | undefined => {
    const plan = plans.find(p => p.activeVersion?.id === planVersionId)
    if (!plan) return undefined
    return plan.options
      .filter(
        o =>
          !o.hidden &&
          (billsNothing(plan) || plan.pricedOptions.some(priced => priced.optionId === o.id))
      )
      .map(o => ({ value: o.alias, label: o.name }))
  }
  const optionName: OptionNamer = (planVersionId, alias) =>
    switchOptions(planVersionId)?.find(o => o.value === alias)?.label
  const others = plans.filter(p => p.id !== currentPlanId)
  const featurePlans: PlanOption[] = others
    .filter(p => p.planType !== PlanType.FREE)
    .map(p => ({ value: p.id, label: p.name }))
  const switchPlans: PlanOption[] = others.flatMap(p =>
    p.activeVersion && (paidSwitch || p.free || p.planType === PlanType.FREE)
      ? [{ value: p.activeVersion.id, label: p.name }]
      : []
  )
  return { planName, optionName, switchOptions, featurePlans, switchPlans, paidSwitch }
}

const CARD_OPTIONS: ChoiceCardOption<'required' | 'optional'>[] = [
  { value: 'required', label: 'Required', hint: 'Checkout collects a card' },
  { value: 'optional', label: 'Optional', hint: 'Can start without a card' },
]

/** A saved switch to a version no plan has active any more stays choosable. */
const withSaved = (options: PlanOption[], saved: string | undefined, planName: PlanNamer) =>
  saved && !options.some(option => option.value === saved)
    ? [...options, { value: saved, label: planName(saved) ?? 'Saved plan version' }]
    : options

/** A trial's terms, bound to a form holding the `TrialTermsForm` fields at its root. */
export const TrialTermsFields = <T extends FieldValues>({
  control,
  isFreePlan,
  currentPlanId,
  withCard = true,
  withDays = true,
}: {
  control: Control<T>
  isFreePlan: boolean
  currentPlanId?: string
  /** Asks whether sign-up takes a card; a subscription created by hand starts as activated. */
  withCard?: boolean
  /** Its length is set beside it (as days or an end date). */
  withDays?: boolean
}) => {
  const c = control as unknown as Control<TrialTermsForm>
  const [atEnd, withoutCard, atEndPlan, withoutCardPlan] = useWatch({
    control: c,
    name: ['atEnd', 'withoutCard', 'atEndPlanVersionId', 'withoutCardPlanVersionId'],
  })
  const { planName, switchOptions, featurePlans, switchPlans, paidSwitch } =
    useTrialPlans(currentPlanId)
  const atEndPlans = withSaved(switchPlans, atEndPlan, planName)
  const withoutCardPlans = withSaved(switchPlans, withoutCardPlan, planName)

  const atEndOptions: ChoiceCardOption<AtEnd>[] = [
    { value: 'convert', label: 'Convert', hint: 'Billing starts' },
    { value: 'manual', label: 'Decide at the end', hint: 'Waits for the account owner' },
    { value: 'cancel', label: 'Cancel', hint: 'Ends with the trial' },
    {
      value: 'switch',
      label: 'Switch plan',
      hint: 'Choose a plan',
      disabled: atEndPlans.length === 0,
    },
  ]
  const withoutCardOptions: ChoiceCardOption<WithoutCard>[] = [
    { value: 'await_payment', label: 'Await payment', hint: 'Invoice issued, paused until paid' },
    { value: 'cancel', label: 'Cancel', hint: 'Ends unpaid' },
    { value: 'convert', label: 'Convert', hint: 'Active, its first invoice unpaid' },
    {
      value: 'switch',
      label: paidSwitch
        ? 'Switch plan'
        : switchPlans.length === 1
          ? `Switch to ${switchPlans[0].label}`
          : 'Switch to a free plan',
      hint: paidSwitch ? 'Choose a plan' : undefined,
      disabled: withoutCardPlans.length === 0,
    },
  ]

  return (
    <div className="space-y-6">
      <div className={cn('grid gap-3', withDays && 'grid-cols-2')}>
        {withDays && (
          <InputFormField
            control={c}
            name="days"
            label="Length"
            type="number"
            inputMode="numeric"
            min={1}
            max={3650}
            step={1}
            rightText="days"
          />
        )}
        <SelectFormField control={c} name="featuresOf" label="Features of">
          <SelectItem value={THIS_PLAN}>This plan</SelectItem>
          {featurePlans.map(plan => (
            <SelectItem key={plan.value} value={plan.value}>
              {plan.label}
            </SelectItem>
          ))}
        </SelectFormField>
      </div>
      {!isFreePlan && (
        <>
          {withCard && (
            <ChoiceCardsFormField
              control={c}
              name="card"
              label="Card at sign-up"
              options={CARD_OPTIONS}
            />
          )}
          <div className="space-y-3">
            <ChoiceCardsFormField
              control={c}
              name="atEnd"
              label="At the end"
              layout="list"
              options={atEndOptions}
            />
            {atEnd === 'switch' && (
              <SwitchTarget
                control={c}
                plan="atEndPlanVersionId"
                option="atEndOption"
                plans={atEndPlans}
                options={switchOptions}
              />
            )}
          </div>
          {atEnd === 'convert' && (
            <div className="space-y-3">
              <ChoiceCardsFormField
                control={c}
                name="withoutCard"
                label="If it can't be charged automatically"
                layout="list"
                options={withoutCardOptions}
              />
              {withoutCard === 'switch' && (
                <SwitchTarget
                  control={c}
                  plan="withoutCardPlanVersionId"
                  option="withoutCardOption"
                  plans={withoutCardPlans}
                  options={switchOptions}
                />
              )}
            </div>
          )}
        </>
      )}
    </div>
  )
}

/** The plan a switch moves to, and the option it names; a plan without that option forgets it. */
const SwitchTarget = ({
  control,
  plan,
  option,
  plans,
  options,
}: {
  control: Control<TrialTermsForm>
  plan: 'atEndPlanVersionId' | 'withoutCardPlanVersionId'
  option: 'atEndOption' | 'withoutCardOption'
  plans: PlanOption[]
  options: (planVersionId?: string) => PlanOption[] | undefined
}) => {
  const planVersionId = useWatch({ control, name: plan })
  const { field } = useController({ control, name: option })
  const known = options(planVersionId)
  const shown = useRef(planVersionId)
  useEffect(() => {
    if (shown.current === planVersionId || !known) return
    shown.current = planVersionId
    if (field.value && field.value !== SAME_OPTION && !known.some(o => o.value === field.value)) {
      field.onChange(SAME_OPTION)
    }
  }, [planVersionId, known, field])
  const named = known ?? []
  // A saved alias the plan no longer shows stays choosable.
  const choices =
    field.value && field.value !== SAME_OPTION && !named.some(o => o.value === field.value)
      ? [...named, { value: field.value, label: field.value }]
      : named
  const saved = Boolean(field.value) && field.value !== SAME_OPTION
  return (
    <div className="grid grid-cols-2 gap-3">
      <SelectFormField control={control} name={plan} label="Switch to" placeholder="Choose a plan">
        {plans.map(p => (
          <SelectItem key={p.value} value={p.value}>
            {p.label}
          </SelectItem>
        ))}
      </SelectFormField>
      {(choices.length > 1 || saved) && (
        <SelectFormField control={control} name={option} label="Option">
          <SelectItem value={SAME_OPTION}>Automatic</SelectItem>
          {choices.map(o => (
            <SelectItem key={o.value} value={o.value}>
              {o.label}
            </SelectItem>
          ))}
        </SelectFormField>
      )}
    </div>
  )
}
