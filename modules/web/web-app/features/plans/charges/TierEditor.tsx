import { Tooltip, TooltipContent, TooltipTrigger } from '@md/ui'
import { HelpCircleIcon, PlusIcon, XIcon } from 'lucide-react'
import { useController } from 'react-hook-form'

import {
  FIELD_INPUT,
  FieldBox,
  REMOVE_COL,
  TABLE_ADD,
  TABLE_FRAME,
  TABLE_HEAD,
  TABLE_REMOVE,
  TABLE_TD,
  TABLE_TEXT,
  TABLE_TH,
} from './fieldParts'
import { setTierEnd, splitLastTier } from './kinds'

import type { TierMode, TierRowLike } from './kinds'
import type { ReactNode } from 'react'
import type { Control, FieldValues } from 'react-hook-form'

const grouped = (value: unknown) => {
  const n = Number(String(value ?? ''))
  return Number.isFinite(n) ? n.toLocaleString('en-US') : String(value ?? '')
}
const digits = (value: string) => value.replace(/[^\d]/g, '')

/**
 * Tiers edited by their last unit. Graduated or volume is the form's "Priced" choice, and what a
 * customer pays shows in its invoice preview. One framed table: where a tier starts, where it ends
 * (the last one has no end), its price per unit, flat fee and cap, its × in the last column.
 */
export const TierEditor = ({
  control,
  symbol,
  mode,
  unitSingular = 'unit',
}: {
  control: Control<FieldValues>
  /** Before each amount: the currency's symbol. */
  symbol: string
  mode: TierMode
  unitSingular?: string
}) => {
  const { field, fieldState } = useController({ control, name: 'rows' })
  const rows = (field.value as TierRowLike[] | undefined) ?? []
  const update = (next: TierRowLike[]) => field.onChange(next)
  const patch = (index: number, change: Partial<TierRowLike>) =>
    update(rows.map((row, i) => (i === index ? { ...row, ...change } : row)))

  const rowsError =
    fieldState.error?.message ??
    (Array.isArray(fieldState.error)
      ? (fieldState.error as { firstUnit?: { message?: string } }[]).find(e => e?.firstUnit)
          ?.firstUnit?.message
      : undefined)
  // Graduated: "1 to [100]", its own units. Volume: "0 under [100]", the totals it prices, the
  // next tier pricing the one typed (billing-core volume_charge).
  const graduated = mode === 'graduated'

  return (
    <div className="space-y-2">
      <div className={TABLE_FRAME}>
        <table className="w-full min-w-[520px] table-fixed text-[13px]">
          <colgroup>
            <col />
            <col />
            <col />
            <col />
            <col />
            <col className={REMOVE_COL} />
          </colgroup>
          <thead className={TABLE_HEAD}>
            <tr>
              <th scope="col" className={TABLE_TH}>
                From
              </th>
              <th scope="col" className={TABLE_TH}>
                <Help
                  label={graduated ? 'To' : 'Under'}
                  text={
                    graduated
                      ? 'You set where a tier ends; the next one starts right after it.'
                      : 'You set where the next tier starts: a total that reaches it is priced there.'
                  }
                />
              </th>
              <th scope="col" className={TABLE_TH}>
                Price per {unitSingular}
              </th>
              <th scope="col" className={TABLE_TH}>
                <Help label="Flat fee" text="Added once when usage enters this tier" />
              </th>
              <th scope="col" className={TABLE_TH}>
                <Help label="Cap" text="This tier never costs more than this, whatever the usage" />
              </th>
              <th scope="col" className={TABLE_TH}>
                <span className="sr-only">Remove</span>
              </th>
            </tr>
          </thead>
          <tbody className="divide-y-[0.5px] divide-foreground/[0.08]">
            {rows.map((row, index) => {
              const last = index === rows.length - 1
              const start = Number(row.firstUnit) + (graduated ? 1 : 0)
              // The first tier and the one after it always stay: a table of tiers has two.
              const removable = index > 0 && rows.length > 2
              return (
                <tr key={index}>
                  <td className={TABLE_TD}>
                    <span className={TABLE_TEXT}>{grouped(start)}</span>
                  </td>
                  <td className={TABLE_TD}>
                    {last ? (
                      <span className={TABLE_TEXT}>and above</span>
                    ) : (
                      <FieldBox align="end">
                        <input
                          inputMode="numeric"
                          aria-label={
                            graduated
                              ? `Last ${unitSingular} of tier ${index + 1}`
                              : `Where tier ${index + 2} starts`
                          }
                          className={FIELD_INPUT}
                          value={grouped(rows[index + 1].firstUnit)}
                          onChange={e => update(setTierEnd(rows, index, digits(e.target.value)))}
                        />
                      </FieldBox>
                    )}
                  </td>
                  <td className={TABLE_TD}>
                    <MoneyCell
                      symbol={symbol}
                      label={`Price per ${unitSingular}, tier ${index + 1}`}
                      value={row.unitPrice}
                      onChange={unitPrice => patch(index, { unitPrice })}
                    />
                  </td>
                  <td className={TABLE_TD}>
                    <MoneyCell
                      symbol={symbol}
                      label={`Flat fee, tier ${index + 1}`}
                      placeholder="None"
                      value={row.flatFee}
                      onChange={flatFee => patch(index, { flatFee: flatFee || undefined })}
                    />
                  </td>
                  <td className={TABLE_TD}>
                    <MoneyCell
                      symbol={symbol}
                      label={`Cap, tier ${index + 1}`}
                      placeholder="None"
                      value={row.flatCap}
                      onChange={flatCap => patch(index, { flatCap: flatCap || undefined })}
                    />
                  </td>
                  <td className={TABLE_TD}>
                    {removable && (
                      <button
                        type="button"
                        className={TABLE_REMOVE}
                        aria-label={`Remove tier ${index + 1}`}
                        onClick={() => update(rows.filter((_, i) => i !== index))}
                      >
                        <XIcon size={13} />
                      </button>
                    )}
                  </td>
                </tr>
              )
            })}
          </tbody>
        </table>
      </div>
      <button
        type="button"
        className={`${TABLE_ADD} -ml-2`}
        onClick={() => update(splitLastTier(rows))}
      >
        <PlusIcon size={14} /> Add a tier
      </button>
      {rowsError && <p className="text-xs text-destructive">{rowsError}</p>}
    </div>
  )
}

/** A label with its (?): what it means, on hover. */
export const Help = ({
  label,
  text,
  wide = false,
}: {
  label: string
  text: ReactNode
  /** A longer explanation, in a wider tooltip. */
  wide?: boolean
}) => (
  <Tooltip>
    <TooltipTrigger asChild>
      <span className="inline-flex cursor-help items-center gap-1">
        {label}{' '}
        <HelpCircleIcon size={11} aria-label={typeof text === 'string' ? text : `About ${label}`} />
      </span>
    </TooltipTrigger>
    <TooltipContent className={wide ? 'max-w-80 text-xs' : 'max-w-56'}>{text}</TooltipContent>
  </Tooltip>
)

/** An amount in a table's column, the currency's symbol before it, the number at the right. */
export const MoneyCell = ({
  symbol,
  label,
  value,
  placeholder,
  suffix,
  onChange,
}: {
  symbol: string
  label: string
  value?: string
  placeholder?: string
  /** After the amount: what it also reads as ("2.9%"). */
  suffix?: ReactNode
  onChange: (value: string) => void
}) => (
  <FieldBox prefix={symbol} suffix={suffix} align="end">
    <input
      inputMode="decimal"
      aria-label={label}
      placeholder={placeholder}
      className={FIELD_INPUT}
      value={value ?? ''}
      onChange={e => onChange(e.target.value.replace(/[^\d.]/g, ''))}
    />
  </FieldBox>
)
