import Decimal from 'decimal.js'
import { PlusIcon, XIcon } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useController } from 'react-hook-form'

import { Help, MoneyCell } from './TierEditor'
import {
  FIELD_INPUT,
  FieldBox,
  REMOVE_COL,
  TABLE_ADD,
  TABLE_FRAME,
  TABLE_HEAD,
  TABLE_REMOVE,
  TABLE_TD,
  TABLE_TH,
} from './fieldParts'
import { addLevel } from './kinds'

import type { LevelRow } from './kinds'
import type { Control, FieldValues } from 'react-hook-form'

const grouped = (value: unknown) => {
  const raw = String(value ?? '')
  if (raw === '') return ''
  const n = Number(raw)
  return Number.isFinite(n) ? n.toLocaleString('en-US') : raw
}
const digits = (value: string) => value.replace(/[^\d]/g, '')

const decimal = (value: string | undefined): Decimal | undefined => {
  try {
    return value?.trim() ? new Decimal(value.trim()) : undefined
  } catch {
    return undefined
  }
}
const asPercent = (rate?: string) => decimal(rate)?.mul(100).toDecimalPlaces(6).toString() ?? ''
const asRate = (percent: string) => decimal(percent)?.div(100).toString() ?? ''

/** A rate per unit of money typed as a share of it: 0.7 (%) stores 0.007. */
const PercentCell = ({
  label,
  value,
  onChange,
}: {
  label: string
  value?: string
  onChange: (rate: string) => void
}) => {
  const [text, setText] = useState(() => asPercent(value))
  useEffect(() => {
    const typed = decimal(asRate(text))
    const stored = decimal(value)
    const same = typed && stored ? typed.eq(stored) : typed === stored
    if (!same) setText(asPercent(value))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value])
  return (
    <FieldBox suffix="%" align="end">
      <input
        inputMode="decimal"
        aria-label={label}
        className={FIELD_INPUT}
        value={text}
        onChange={e => {
          const typed = e.target.value.replace(/[^\d.]/g, '')
          setText(typed)
          onChange(asRate(typed))
        }}
      />
    </FieldBox>
  )
}

/** The first message of the levels' errors: the list's own, else a level's field's. */
const levelsError = (error: unknown): string | undefined => {
  if (!error || typeof error !== 'object') return undefined
  const { message, root } = error as { message?: string; root?: { message?: string } }
  if (message || root?.message) return message || root?.message
  if (!Array.isArray(error)) return undefined
  for (const level of error as (Record<string, { message?: string }> | undefined)[]) {
    const message = level && Object.values(level).find(field => field?.message)?.message
    if (message) return message
  }
  return undefined
}

/**
 * A capacity charge's levels (`thresholds`): each the usage it includes, its fee per period and
 * the rate of the usage above it, the customer picking one.
 */
export const LevelEditor = ({
  control,
  symbol,
  per,
  unitPlural,
  perUnit,
  many,
  moneyUnit,
}: {
  control: Control<FieldValues>
  /** Before each amount: the currency's symbol. */
  symbol: string
  /** The period a fee is for: "month". */
  per: string
  unitPlural: string
  /** What overage is priced per: "per call". */
  perUnit: string
  /** Levels may be added and removed (a plan's); otherwise the one level is priced. */
  many: boolean
  /** The metric counts money: the overage is a share of the amount above the level. */
  moneyUnit?: boolean
}) => {
  const { field, fieldState } = useController({ control, name: 'thresholds' })
  const levels = (field.value as LevelRow[] | undefined) ?? []
  const update = (next: LevelRow[]) => field.onChange(next)
  const patch = (index: number, change: Partial<LevelRow>) =>
    update(levels.map((level, i) => (i === index ? { ...level, ...change } : level)))
  const error = levelsError(fieldState.error)
  const several = levels.length > 1

  return (
    <div className="space-y-2">
      <div className={TABLE_FRAME}>
        <table className="w-full min-w-[420px] table-fixed text-[13px]">
          <colgroup>
            <col />
            <col />
            <col />
            {many && <col className={REMOVE_COL} />}
          </colgroup>
          <thead className={TABLE_HEAD}>
            <tr>
              <th scope="col" className={TABLE_TH}>
                {several ? 'Level' : 'Includes'}
              </th>
              <th scope="col" className={TABLE_TH}>
                Price / {per}
              </th>
              <th scope="col" className={TABLE_TH}>
                {moneyUnit ? (
                  <Help
                    label="Overage"
                    text={`A share of the amount above the level, billed after each ${per}.`}
                  />
                ) : (
                  <Help
                    label={`Overage ${perUnit}`}
                    text={`Usage above the level, billed after each ${per}.`}
                  />
                )}
              </th>
              {many && (
                <th scope="col" className={TABLE_TH}>
                  <span className="sr-only">Remove</span>
                </th>
              )}
            </tr>
          </thead>
          <tbody className="divide-y-[0.5px] divide-foreground/[0.08]">
            {levels.map((level, index) => (
              <tr key={index}>
                <td className={TABLE_TD}>
                  <FieldBox suffix={unitPlural} align="end">
                    <input
                      inputMode="numeric"
                      aria-label={`Usage included, level ${index + 1}`}
                      className={FIELD_INPUT}
                      value={grouped(level.included)}
                      onChange={e => {
                        const raw = digits(e.target.value)
                        patch(index, { included: raw === '' ? undefined : Number(raw) })
                      }}
                    />
                  </FieldBox>
                </td>
                <td className={TABLE_TD}>
                  <MoneyCell
                    symbol={symbol}
                    label={`Price per ${per}, level ${index + 1}`}
                    value={level.rate}
                    onChange={rate => patch(index, { rate })}
                  />
                </td>
                <td className={TABLE_TD}>
                  {moneyUnit ? (
                    <PercentCell
                      label={`Overage, level ${index + 1}`}
                      value={level.overageRate}
                      onChange={overageRate => patch(index, { overageRate })}
                    />
                  ) : (
                    <MoneyCell
                      symbol={symbol}
                      label={`Overage ${perUnit}, level ${index + 1}`}
                      value={level.overageRate}
                      onChange={overageRate => patch(index, { overageRate })}
                    />
                  )}
                </td>
                {many && (
                  <td className={TABLE_TD}>
                    {/* The last level stays: a capacity charge has one at least. */}
                    {several && (
                      <button
                        type="button"
                        className={TABLE_REMOVE}
                        aria-label={`Remove level ${index + 1}`}
                        onClick={() => update(levels.filter((_, i) => i !== index))}
                      >
                        <XIcon size={13} />
                      </button>
                    )}
                  </td>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {many && (
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            className={`${TABLE_ADD} -ml-2`}
            onClick={() => update(addLevel(levels))}
          >
            <PlusIcon size={14} /> Add a level
          </button>
          <span className="text-xs text-muted-foreground">
            The customer picks a level when they subscribe.
          </span>
        </div>
      )}

      {error && <p className="text-xs text-destructive">{error}</p>}
    </div>
  )
}
