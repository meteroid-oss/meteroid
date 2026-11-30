import {
  InputFormField,
  SelectFormField,
  SelectItem,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@md/ui'
import { InfoIcon } from 'lucide-react'
import { useFormContext, useWatch } from 'react-hook-form'

import {
  AT_LIMIT_OPTIONS,
  CREDIT_AT_LIMIT_OPTIONS,
  type LimitCounting,
  PERIOD_UNITS,
  RESETS_OPTIONS,
} from '@/features/entitlements/model'
import { PlanLockChip } from '@/features/settings/components/PlanLockChip'

const InfoTooltip = ({ children }: { children: React.ReactNode }) => (
  <Tooltip>
    <TooltipTrigger asChild>
      <InfoIcon className="h-3.5 w-3.5 cursor-help text-muted-foreground" />
    </TooltipTrigger>
    <TooltipContent multiline className="max-w-72">
      {children}
    </TooltipContent>
  </Tooltip>
)

/**
 * Resets, behavior at the limit and alerts of a limit, under `name` (`policy`, `policyOverride`).
 * `creditDenyLocked`: a credit limit cannot deny access in this edition.
 */
export const PolicyFields = ({
  name,
  counting,
  creditDenyLocked = false,
}: {
  name: string
  counting: LimitCounting
  creditDenyLocked?: boolean
}) => {
  const { control } = useFormContext()
  const [resets, atLimit] = useWatch({ control, name: [`${name}.resets`, `${name}.atLimit`] })

  if (counting === 'credits')
    return (
      <SelectFormField
        name={`${name}.atLimit`}
        label="When the limit is reached"
        control={control}
        containerClassName="sm:max-w-xs"
        labelTooltip={
          <InfoTooltip>
            <p>
              <strong>Deny access:</strong> checks return no access once the balance is used up.
            </p>
            <p className="mt-2">
              <strong>Allow overage:</strong> checks keep granting access; usage past zero is
              invoiced.
            </p>
          </InfoTooltip>
        }
      >
        {CREDIT_AT_LIMIT_OPTIONS.map(([value, label]) =>
          value === 'DENY_NEW' && creditDenyLocked ? (
            <SelectItem key={value} value={value} disabled>
              <span className="flex items-center gap-2">
                {label}
                <PlanLockChip />
              </span>
            </SelectItem>
          ) : (
            <SelectItem key={value} value={value}>
              {label}
            </SelectItem>
          )
        )}
      </SelectFormField>
    )

  if (counting === 'app')
    return (
      <InputFormField
        name={`${name}.thresholds`}
        label="Alerts at (%)"
        control={control}
        placeholder="80, 100"
        labelTooltip={
          <InfoTooltip>
            Checks deny new items once the count reaches the limit. Nothing resets. Alerts fire at
            these percentages of the limit.
          </InfoTooltip>
        }
      />
    )

  const periodic = resets === 'CALENDAR' || resets === 'FIXED' || resets === 'SLIDING'

  return (
    <div className="grid gap-x-4 gap-y-1 sm:grid-cols-2">
      <SelectFormField
        name={`${name}.resets`}
        label="Resets"
        control={control}
        labelTooltip={<InfoTooltip>When the counted usage goes back to zero.</InfoTooltip>}
      >
        {RESETS_OPTIONS.map(([value, label]) => (
          <SelectItem key={value} value={value}>
            {label}
          </SelectItem>
        ))}
      </SelectFormField>
      {periodic && (
        <div className="grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)] items-start gap-2">
          <InputFormField
            name={`${name}.periodInterval`}
            label="Every"
            control={control}
            inputMode="numeric"
          />
          <SelectFormField name={`${name}.periodUnit`} label="Unit" control={control}>
            {PERIOD_UNITS.map(unit => (
              <SelectItem key={unit} value={unit}>
                {unit.toLowerCase()}s
              </SelectItem>
            ))}
          </SelectFormField>
        </div>
      )}
      <SelectFormField
        name={`${name}.atLimit`}
        label="When the limit is reached"
        control={control}
        labelTooltip={
          <InfoTooltip>
            <p>
              <strong>Deny access:</strong> checks return no access once usage passes the limit
              (plus grace). Your app enforces the check; usage is still recorded and billed if the
              plan prices it.
            </p>
            <p className="mt-2">
              <strong>Allow overage:</strong> checks keep granting access and flag usage over the
              limit as overage. It is billed only if the plan has a usage price for this metric.
            </p>
          </InfoTooltip>
        }
      >
        {AT_LIMIT_OPTIONS.map(([value, label]) => (
          <SelectItem key={value} value={value}>
            {label}
          </SelectItem>
        ))}
      </SelectFormField>
      {atLimit === 'DENY' && (
        <InputFormField
          name={`${name}.gracePct`}
          label="Grace (%)"
          control={control}
          labelTooltip={
            <InfoTooltip>Extra usage allowed past the limit before checks deny access.</InfoTooltip>
          }
          inputMode="numeric"
          placeholder="0"
        />
      )}
      <InputFormField
        name={`${name}.thresholds`}
        label="Alerts at (%)"
        control={control}
        placeholder="80, 100"
        containerClassName="sm:col-span-2"
        labelTooltip={
          <InfoTooltip>Usage alerts fire at these percentages of the limit.</InfoTooltip>
        }
      />
    </div>
  )
}
