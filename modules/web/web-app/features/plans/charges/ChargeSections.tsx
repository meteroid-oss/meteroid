import {
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  SidePanelSection,
  Tabs,
  TabsList,
  TabsTrigger,
  cn,
} from '@md/ui'
import { useId, type ReactNode } from 'react'

import { FIELD_HINT, FIELD_LABEL } from '@/components/form/fieldStyles'
import { termAdverb, termFormValue, termLabel } from '@/features/plans/currencies/priceCells'
import { MetricCombobox } from '@/features/plans/pricecomponents/StructuralFields'
import { FREQUENCY_LABELS, timingChoices } from '@/features/pricing/configure/priceChoices'

import { FormFooter, ChargeLayout, Fields, UnitField, useChargeShape } from './InlineChargeFields'
import { InvoicePreview } from './InvoicePreview'
import { QuantityField } from './QuantityField'
import { FIELD_BOX, FIELD_SELECT, PanelRow, PanelRows, PanelValue } from './fieldParts'
import { includedUsage } from './kinds'

import type { ChargeBodyContext } from './InlineChargeFields'
import type { Billing, Cadence, ChargeLock, ChargeShape, RatingModel } from './compile'
import type { Frequency, TimingChoice } from '@/features/pricing/configure/priceChoices'
import type { Methods } from '@/hooks/useZodForm'
import type { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import type { FieldValues, UseFormSetValue } from 'react-hook-form'
import type { z } from 'zod'

// The charge form as the "Configure price" panel lays it out: sections of the side panel, the same
// fields and shape rules as the in-place body (useChargeShape). Price first (its model, where there
// is a choice, and its amounts), then Billing as settings rows, then the panel's own sections
// (discount, quantities) and the name on the invoice. What can't change reads as text.

/** What each rating model means, under the pricing model. */
const MODEL_HINTS: Partial<Record<RatingModel, string>> = {
  flat: 'One amount each period.',
  per_unit: 'An amount for each unit.',
  tiered: 'Each unit priced by the tier it falls in.',
  volume: 'Every unit at the rate of the tier the total reaches.',
  package: 'Units billed in blocks, a block started counting in full.',
  by_dimension: 'A rate per value of a dimension, e.g. per model.',
  percentage: 'A share of an amount the metric sums, e.g. 2.9% of payments.',
  dynamic: 'The amount on the events, billed as it is.',
  included: 'A fixed fee for an included amount, then overage.',
  credit_pack: 'Credits sold in a pack.',
}

/** A labelled field of a section: its label above it, a hint under it. */
export const PanelField = ({
  label,
  hint,
  htmlFor,
  className,
  children,
}: {
  label: ReactNode
  hint?: ReactNode
  htmlFor?: string
  className?: string
  children: ReactNode
}) => (
  <div className={cn('flex min-w-0 flex-col gap-1', className)}>
    <Label htmlFor={htmlFor} className={FIELD_LABEL}>
      {label}
    </Label>
    {children}
    {hint && <div className={FIELD_HINT}>{hint}</div>}
  </div>
)

/** A choice of a form as field tabs: every option shown, those it can't take disabled. */
export function FieldChoice<T extends string>({
  label,
  value,
  choices,
  labels,
  onChange,
}: {
  label: string
  value: T | undefined
  choices: TimingChoice<T>[]
  labels: Record<T, string>
  onChange: (value: T) => void
}) {
  return (
    <Tabs value={value ?? ''} onValueChange={next => next !== value && onChange(next as T)}>
      <TabsList variant="field" aria-label={label} className="flex w-full">
        {choices.map(choice => (
          <TabsTrigger
            key={choice.value}
            value={choice.value}
            disabled={choice.disabled && choice.value !== value}
            title={choice.reason}
            className="min-w-0 flex-1"
          >
            {labels[choice.value]}
          </TabsTrigger>
        ))}
      </TabsList>
    </Tabs>
  )
}

const BILLING_LABELS: Record<Billing, string> = { advance: 'In advance', arrears: 'In arrears' }

export interface ChargeSectionsSlots {
  /** Before the sections: a note on the price shown (a catalog price, used as it is). */
  notice?: ReactNode
  /** "On the invoice": the name on the invoice, as the panel lays it out. */
  name?: ReactNode
  /** The name comes first (a charge new to the deal, named here); otherwise last. */
  nameFirst?: boolean
  /** The cadence the plan bills on: a different one is pointed out. */
  planCadence?: BillingPeriod
  /** After Billing: the panel's own sections (discount, quantities). */
  after?: ReactNode
  /** Billing's first rows: the panel's own. */
  billingRows?: ReactNode
  /** Price's first rows, before what it charges for: the currency it is priced in. */
  priceRows?: ReactNode
}

/** How a charge bills, after its frequency: "in advance", "after use". */
const timingWords = (s: ChargeShape): string =>
  s.billing === 'advance' ? 'in advance' : s.source === 'metered' ? 'after use' : 'in arrears'

export const ChargeSections = ({
  shape,
  onShapeChange,
  methods,
  currency,
  term,
  lock,
  context,
  newProduct,
  familyLocalId,
  manyLevels = false,
  lead,
  slots = {},
  readOnly = false,
  footer,
  previewName,
}: {
  /** The charge's name, its invoice line's in the preview. */
  previewName?: string
  shape: ChargeShape
  onShapeChange: (shape: ChargeShape) => void
  methods: Methods<z.ZodType>
  currency: string
  term: BillingPeriod
  lock?: ChargeLock
  context: ChargeBodyContext
  newProduct: boolean
  familyLocalId?: string
  manyLevels?: boolean
  /** First in Price: what it charges for (a new charge). */
  lead?: ReactNode
  slots?: ChargeSectionsSlots
  /** Its fields shown, not edited (a catalog price looked at); the panel's own sections stay. */
  readOnly?: boolean
  footer: {
    remove?: { label: string; onClick: () => void; disabled?: boolean }
    actions: ReactNode
  }
}) => {
  const modelId = useId()
  const frequencyId = useId()
  const {
    control,
    values,
    s,
    creditUnit,
    metricId,
    metric,
    unit,
    moneyUnit,
    seat,
    cadence,
    per,
    recurring,
    allowance,
    applyShape,
    fits,
    setIncluded,
    addTier,
    pickModel,
    setCadence,
    models,
  } = useChargeShape({
    shape,
    onShapeChange,
    methods,
    currency,
    term,
    lock,
    context,
    newProduct,
    familyLocalId,
  })
  const timing = timingChoices(s, lock)
  const frequency: Frequency = recurring ? termFormValue(cadence) : 'ONCE'
  const pickFrequency = (next: Frequency) => {
    if (next === frequency) return
    if (next === 'ONCE') {
      const fitted = fits({ recurrence: 'one_time' })
      if (fitted) applyShape(fitted)
      return
    }
    if (!recurring) {
      const fitted = fits({ recurrence: 'recurring' })
      if (!fitted) return
      applyShape(fitted)
    }
    setCadence(next as Cadence)
  }
  const pickBilling = (billing: Billing) => {
    const fitted = fits({ billing })
    if (fitted) applyShape(fitted)
  }
  const model = allowance ? 'per_unit' : s.model
  const ownModels = s.model === 'credit_pack' || s.model === 'included'
  // The model is a choice only where there is one to make; one model goes without saying.
  const choosesModel = !ownModels && models.length > 1
  const modelLabel = models.find(([option]) => option === model)?.[1] ?? model
  const every = recurring ? `/ ${per}` : 'once'
  // Seats read as seats: "An amount for each seat."
  const modelHint = (
    model === 'flat' && !recurring ? 'One amount, billed once.' : (MODEL_HINTS[model] ?? '')
  ).replace(/\bunit(s?)\b/g, (_, plural) =>
    s.source === 'seats' ? `${seat}${plural}` : `unit${plural}`
  )
  const view = s.source === 'metered' && (s.model === 'per_unit' || allowance) ? 'unit' : s.model
  // An amount priced in a credit unit reads in it, not in the currency.
  const money =
    values.creditUnitId && creditUnit ? creditUnit.pluralName || creditUnit.name : undefined

  // Billing: the frequencies it can take ("Once" only where a charge can bill once), and "Billed"
  // only for a fixed fee that bills either way; otherwise its timing is said under the frequency.
  const frequencies = timing.frequency.filter(
    choice => !choice.disabled || choice.value === frequency
  )
  const choosesBilling =
    s.source === 'fixed' && recurring && timing.billing.every(choice => !choice.disabled)
  const planCadence = slots.planCadence
  const cadenceHint =
    !recurring || planCadence === undefined
      ? undefined
      : planCadence === cadence
        ? 'Same as the plan'
        : `The plan bills ${termLabel(planCadence).toLowerCase()}; the subscription bills on the shortest cadence`
  const frequencyHint = !recurring
    ? 'Billed when the subscription starts'
    : [
        choosesBilling ? undefined : `${FREQUENCY_LABELS[frequency]}, ${timingWords(s)}`,
        cadenceHint,
      ]
        .filter(Boolean)
        .join(' · ')
  const fixedFrequency = readOnly || frequencies.length < 2
  const nameFirst = Boolean(slots.nameFirst)

  return (
    <ChargeLayout
      // Shown in the panel's rail, where it has one ("On the invoice").
      preview={
        <InvoicePreview
          key={`${s.source}-${s.model === 'included'}`}
          shape={s}
          values={values}
          name={previewName}
          currency={currency}
          per={per}
          adverb={termAdverb(cadence)}
          seat={seat}
          unit={unit}
          metricName={metric?.name}
          creditUnitName={creditUnit?.pluralName || creditUnit?.name}
        />
      }
      footer={<FormFooter remove={footer.remove}>{footer.actions}</FormFooter>}
    >
      {slots.notice}
      {nameFirst && slots.name}
      <SidePanelSection title="Price">
        {slots.priceRows && <PanelRows>{slots.priceRows}</PanelRows>}
        <fieldset disabled={readOnly} className="contents">
          {lead}
          {newProduct && s.source === 'metered' && (
            <div className="max-w-sm">
              <MetricCombobox methods={methods} familyLocalId={familyLocalId} />
            </div>
          )}
          {newProduct && s.source === 'seats' && (
            <QuantityField
              control={control}
              setValue={methods.setValue as unknown as UseFormSetValue<FieldValues>}
              quantityId={values.quantityId as string | undefined}
            />
          )}
          {choosesModel && (
            <PanelField label="Pricing model" htmlFor={modelId} hint={modelHint || undefined}>
              {readOnly ? (
                // Shown, not chosen: a value as the fields beside it show theirs.
                <div id={modelId} className={FIELD_BOX}>
                  {modelLabel}
                </div>
              ) : (
                <Select value={model} onValueChange={next => pickModel(next as RatingModel)}>
                  <SelectTrigger id={modelId} className={FIELD_SELECT}>
                    <SelectValue>{modelLabel}</SelectValue>
                  </SelectTrigger>
                  <SelectContent>
                    {models.map(([option, label]) => (
                      <SelectItem key={option} value={option}>
                        {label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              )}
            </PanelField>
          )}
          <div key={`${s.source}-${view}`} className="flex flex-col gap-4">
            <Fields
              shape={s}
              control={control}
              currency={currency}
              per={per}
              every={every}
              seat={seat}
              unit={unit}
              metricId={metricId}
              allowance={allowance}
              included={includedUsage(s, values)}
              onIncluded={setIncluded}
              onAddTier={addTier}
              levels={{ many: manyLevels, moneyUnit }}
              money={money}
              fullWidth
            />
          </div>
          {s.source === 'seats' && (
            <div className="grid gap-3 sm:grid-cols-2">
              <UnitField
                control={control}
                name="minSlots"
                label={`Fewest ${seat}s`}
                kind="count"
                suffix={`${seat}s`}
              />
              <UnitField
                control={control}
                name="maxSlots"
                label={`Most ${seat}s`}
                kind="count"
                suffix={`${seat}s`}
              />
            </div>
          )}
        </fieldset>
      </SidePanelSection>

      <SidePanelSection title="Billing">
        <PanelRows>
          {slots.billingRows}
          <PanelRow
            label="Frequency"
            hint={frequencyHint || undefined}
            htmlFor={fixedFrequency ? undefined : frequencyId}
          >
            {fixedFrequency ? (
              <PanelValue>{FREQUENCY_LABELS[frequency]}</PanelValue>
            ) : (
              <Select value={frequency} onValueChange={next => pickFrequency(next as Frequency)}>
                <SelectTrigger id={frequencyId} className={FIELD_SELECT}>
                  <SelectValue>{FREQUENCY_LABELS[frequency]}</SelectValue>
                </SelectTrigger>
                <SelectContent>
                  {frequencies.map(choice => (
                    <SelectItem key={choice.value} value={choice.value}>
                      {FREQUENCY_LABELS[choice.value]}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            )}
          </PanelRow>
          {choosesBilling && (
            <PanelRow label="Billed" hint="At the start of each period, or after it">
              {readOnly ? (
                <PanelValue>{BILLING_LABELS[s.billing]}</PanelValue>
              ) : (
                <FieldChoice<Billing>
                  label="Billed"
                  value={s.billing}
                  choices={timing.billing}
                  labels={BILLING_LABELS}
                  onChange={pickBilling}
                />
              )}
            </PanelRow>
          )}
        </PanelRows>
      </SidePanelSection>

      {slots.after}
      {!nameFirst && slots.name}
    </ChargeLayout>
  )
}
