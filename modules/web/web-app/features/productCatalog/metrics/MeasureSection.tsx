import { useFormContext, useWatch } from 'react-hook-form'

import { ChoiceCards } from '@/components/form/ChoiceCards'
import { SettingsSection } from '@/features/settings/components/SettingsSection'

export type Measure = { measures: 'QUANTITY' | 'MONEY'; amountsIn: 'WHOLE' | 'MINOR' }

/** What a saved metric measures. */
export const measureOf = (metric: {
  countsMoney: boolean
  moneyInMinorUnits: boolean
}): Measure => ({
  measures: metric.countsMoney ? 'MONEY' : 'QUANTITY',
  amountsIn: metric.countsMoney && metric.moneyInMinorUnits ? 'MINOR' : 'WHOLE',
})

/** A metric of money reads amounts as written: the server scales minor units per currency. */
export const MONEY_CONVERSION = { factor: 1, rounding: 'NONE' as const }

interface MeasureSectionProps {
  /** The event property summed, shown in the example. */
  aggregationKey?: string
  /** Shown on a metric already billing. */
  live?: boolean
}

/** Whether a metric counts a quantity or an amount of money, and how its events write amounts. */
export const MeasureSection = ({ aggregationKey, live }: MeasureSectionProps) => {
  const { control, setValue } = useFormContext()
  const [measures, amountsIn] = useWatch({ control, name: ['measures', 'amountsIn'] }) as [
    Measure['measures'] | undefined,
    Measure['amountsIn'] | undefined,
  ]
  const key = aggregationKey?.trim() || 'amount'
  const set = (name: 'measures' | 'amountsIn', value: string) =>
    setValue(name, value, { shouldDirty: true, shouldValidate: true })

  return (
    <SettingsSection
      title="What it measures"
      description="A quantity is priced per unit. An amount of money can also be billed as a percentage of it, such as 2.9% of payment volume."
    >
      <div className="space-y-4">
        <ChoiceCards
          value={measures ?? 'QUANTITY'}
          onChange={value => set('measures', value)}
          options={[
            { value: 'QUANTITY', label: 'A quantity', hint: 'Tokens, gigabytes, API calls…' },
            {
              value: 'MONEY',
              label: 'An amount of money',
              hint: 'Payment volume, revenue, spend…',
            },
          ]}
        />
        {measures === 'MONEY' && (
          <div className="space-y-2">
            <div className="text-sm font-medium">Amounts in events are written in</div>
            <ChoiceCards
              value={amountsIn ?? 'WHOLE'}
              onChange={value => set('amountsIn', value)}
              options={[
                { value: 'WHOLE', label: 'Whole units', hint: `"${key}": 19.99 is 19.99` },
                {
                  value: 'MINOR',
                  label: "The currency's smallest unit",
                  hint: `"${key}": 1999 is 19.99 in euros`,
                },
              ]}
            />
            <p className="text-xs text-muted-foreground">
              Each event is read in the currency of the subscription it bills, never converted. In
              the smallest unit, 1999 is 19.99 euros, 1,999 yen or 1.999 Kuwaiti dinars.
            </p>
          </div>
        )}
        {live && (
          <p className="text-xs text-muted-foreground">
            Changing this changes how the usage of periods not yet invoiced is billed.
          </p>
        )}
      </div>
    </SettingsSection>
  )
}
