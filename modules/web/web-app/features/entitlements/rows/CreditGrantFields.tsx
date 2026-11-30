import {
  Badge,
  Button,
  GenericFormField,
  InputFormField,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@md/ui'
import { AlertTriangle } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { useFormContext, useWatch } from 'react-hook-form'

import {
  CREDIT_FIELD,
  CREDIT_CADENCES,
  CREDIT_NEW_FIELD,
  CREDIT_PERIOD_LABEL,
  CREDITS_OFF_STATUS,
  type CreditPeriodKey,
  cadenceLabel,
  creditExpiryLabel,
  creditKindLabel,
  creditLockLabel,
  creditPeriodLabel,
  creditSection,
  grantOwner,
  hasAnyCredits,
  lockEditedInPricing,
  overageLabel,
  periodAmount,
} from '@/features/entitlements/creditGrants'
import { creditAmountLabel } from '@/features/entitlements/model'
import { EditInPricingLink } from '@/features/entitlements/rows/EditInPricing'
import { useCreditUnit } from '@/features/entitlements/useCreditUnit'
import {
  type CreditGrant,
  CreditGrantLock,
  type Feature,
} from '@/rpc/api/entitlements/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

import type { RowForm } from '@/features/entitlements/rows/rowForm'

const KindBadge = ({ children }: { children: ReactNode }) => (
  <Badge variant="outline" size="sm" className="font-normal">
    {children}
  </Badge>
)

type CadenceKey = NonNullable<RowForm['creditCadence']>

type PeriodChoice = { value: string; label: string; period: CreditPeriodKey; cadence?: CadenceKey }

/** A new amount every period on each option's cadence or on one, or once. */
const periodChoices = (addable: CreditPeriodKey[]): PeriodChoice[] =>
  addable.flatMap((period): PeriodChoice[] =>
    period === 'once'
      ? [{ value: 'once', label: CREDIT_PERIOD_LABEL.once, period }]
      : [
          { value: 'cycle', label: CREDIT_PERIOD_LABEL.cycle, period },
          ...CREDIT_CADENCES.map(c => {
            const key = BillingPeriod[c] as CadenceKey
            return { value: `cycle:${key}`, label: cadenceLabel(c), period, cadence: key }
          }),
        ]
  )

const choiceOf = (period: CreditPeriodKey | undefined, cadence: CadenceKey | undefined) =>
  period === 'cycle' && cadence ? `cycle:${cadence}` : (period ?? '')

const capitalize = (s: string) => s.charAt(0).toUpperCase() + s.slice(1)

const ReadOnlyField = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex flex-col gap-2 py-2">
    <Label className="text-xs font-normal dark:text-muted-foreground">{label}</Label>
    <div className="flex flex-wrap items-center gap-2 text-sm">{children}</div>
  </div>
)

/**
 * The credits a plan version's or an add-on's charges grant of a credit limit: each period that
 * grants some, one amount with its period for a period that grants none yet, or, on an add-on
 * that is no credit pack, none (its charge is changed in pricing).
 */
export const CreditGrantFields = ({
  grant,
  feature,
  off = false,
  onLeave,
}: {
  grant: CreditGrant
  feature: Feature
  /** The feature is off on the owner: its credits are kept, and refused. */
  off?: boolean
  /** Closes the drawer when it links away, to the owner's pricing. */
  onLeave?: () => void
}) => {
  const { control, setValue } = useFormContext<RowForm>()
  const newAmount = useWatch({ control, name: CREDIT_NEW_FIELD })
  const cadence = useWatch({ control, name: 'creditCadence' })
  const unit = useCreditUnit(feature)
  const [adding, setAdding] = useState(false)
  const section = creditSection(grant)
  const overage = overageLabel(grant.overagePrices)
  const unitText = unit?.pluralName ?? 'credits'
  const showsNew = section.addable.length > 0 && (section.periods.length === 0 || adding)
  const canAdd = section.addable.length > 0 && !showsNew
  const newChoices = periodChoices(section.addable)
  if (!section.periods.length && !section.addable.length && !section.notCreditPack && !overage)
    return null

  const periodField = (period: CreditPeriodKey) => {
    const amount = periodAmount(grant, period)
    if (!amount) return null
    const kind = <KindBadge>{creditKindLabel(amount)}</KindBadge>
    const lock = creditLockLabel(amount)
    const label = creditPeriodLabel(period, amount)
    const expiry = creditExpiryLabel(amount)
    if (!lock)
      return (
        <InputFormField
          key={period}
          control={control}
          name={CREDIT_FIELD[period]}
          label={label}
          description={expiry && capitalize(expiry)}
          inputMode="decimal"
          rightText={unitText}
          rightLabel={
            period === 'cycle' ? (
              // The charge's cadence is its own: it changes in pricing.
              <span className="flex items-center gap-2">
                {kind}
                <EditInPricingLink owner={grantOwner(grant)} onNavigate={onLeave} />
              </span>
            ) : (
              kind
            )
          }
        />
      )
    return (
      <ReadOnlyField key={period} label={label}>
        <span className="tabular-nums">
          {amount.varies ? 'Varies' : creditAmountLabel(amount.amount ?? '0', unit)}
        </span>
        {expiry && <span className="text-muted-foreground">· {expiry}</span>}
        {kind}
        {!(amount.varies && amount.lock === CreditGrantLock.VARIES) && (
          <Badge variant="secondary" size="sm" className="font-normal">
            {lock}
          </Badge>
        )}
        {lockEditedInPricing(amount) && (
          <EditInPricingLink owner={grantOwner(grant)} onNavigate={onLeave} />
        )}
      </ReadOnlyField>
    )
  }

  return (
    <div className="space-y-3">
      <h3 className="text-sm font-semibold">Credits</h3>
      {section.periods.length > 0 && (
        <div className="grid gap-x-4 gap-y-1 sm:grid-cols-2">
          {section.periods.map(periodField)}
        </div>
      )}
      {section.notCreditPack && (
        <div className="flex flex-wrap items-center gap-2 text-sm">
          <span className="text-muted-foreground">No credits</span>
          <EditInPricingLink
            owner={grantOwner(grant)}
            onNavigate={onLeave}
            label="Add a credit pack in pricing"
          />
        </div>
      )}
      {showsNew && (
        <div className="grid gap-x-4 gap-y-1 sm:grid-cols-2">
          <InputFormField
            control={control}
            name={CREDIT_NEW_FIELD}
            label="Amount"
            inputMode="decimal"
            rightText={unitText}
          />
          {newChoices.length > 1 ? (
            <GenericFormField
              control={control}
              name="creditPeriod"
              label="Period"
              render={({ field }) => (
                <Select
                  value={choiceOf(field.value, cadence)}
                  onValueChange={value => {
                    const choice = newChoices.find(c => c.value === value)
                    if (!choice) return
                    field.onChange(choice.period)
                    setValue('creditCadence', choice.cadence, { shouldDirty: true })
                  }}
                >
                  <SelectTrigger ref={field.ref}>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {newChoices.map(choice => (
                      <SelectItem key={choice.value} value={choice.value}>
                        {choice.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              )}
            />
          ) : (
            <ReadOnlyField label="Period">{CREDIT_PERIOD_LABEL[section.addable[0]]}</ReadOnlyField>
          )}
        </div>
      )}
      {canAdd && (
        <Button
          type="button"
          variant="link"
          size="sm"
          className="h-auto p-0"
          onClick={() => setAdding(true)}
        >
          Add credits {CREDIT_PERIOD_LABEL[section.addable[0]].toLowerCase()}
        </Button>
      )}
      {overage && <p className="text-sm text-muted-foreground">{overage}</p>}
      {off && (hasAnyCredits(grant) || !!newAmount?.trim()) && (
        <div className="flex items-start gap-2 rounded-md border border-warning/40 bg-warning/10 px-3 py-2 text-xs">
          <AlertTriangle size={14} className="shrink-0 text-warning" />
          {CREDITS_OFF_STATUS}
        </div>
      )}
    </div>
  )
}
