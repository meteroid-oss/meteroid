import {
  Button,
  Input,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Textarea,
} from '@md/ui'
import { PlusIcon, XIcon } from 'lucide-react'

import { type CustomPrice } from '@/rpc/api/pricingpage/v1/pricingpage_pb'

/** A price the card reads as written, as the form holds it: lines one per row. */
export interface DraftCustomPrice {
  key: string
  /** '' for any. */
  option: string
  currency: string
  amount: string
  detail: string
  detailHint: string
  lines: string
}

export const MAX_CUSTOM_AMOUNT_LENGTH = 30

const ANY = '*'

let nextKey = 0
const newKey = () => `custom-${nextKey++}`

export const fromCustomPrices = (prices: CustomPrice[]): DraftCustomPrice[] =>
  prices.map(price => ({
    key: newKey(),
    option: price.option ?? '',
    currency: price.currency ?? '',
    amount: price.amount,
    detail: price.detail ?? '',
    detailHint: price.detailHint ?? '',
    lines: price.lines.join('\n'),
  }))

export const toCustomPrices = (drafts: DraftCustomPrice[]) =>
  drafts
    .filter(draft => draft.amount.trim())
    .map(draft => ({
      option: draft.option || undefined,
      currency: draft.currency || undefined,
      amount: draft.amount.trim(),
      detail: draft.detail.trim() || undefined,
      detailHint: draft.detailHint.trim() || undefined,
      lines: draft.lines
        .split('\n')
        .map(line => line.trim())
        .filter(Boolean),
    }))

const scopeKey = (draft: DraftCustomPrice) => `${draft.option}|${draft.currency}`

/** The card's price as written, per option and currency, in place of the computed one. */
export const CustomPrices = ({
  value,
  onChange,
  options,
  currencies,
  readOnly,
}: {
  value: DraftCustomPrice[]
  onChange: (next: DraftCustomPrice[]) => void
  /** The page's options and currencies, to scope a price to. */
  options: { alias: string; name: string }[]
  currencies: string[]
  readOnly?: boolean
}) => {
  const update = (key: string, patch: Partial<DraftCustomPrice>) =>
    onChange(value.map(draft => (draft.key === key ? { ...draft, ...patch } : draft)))
  const taken = new Set(value.map(scopeKey))
  const add = () => {
    const free = [
      { option: '', currency: '' },
      ...options.map(o => ({ option: o.alias, currency: '' })),
    ]
      .concat(currencies.map(currency => ({ option: '', currency })))
      .find(scope => !taken.has(`${scope.option}|${scope.currency}`))
    onChange([
      ...value,
      {
        key: newKey(),
        option: free?.option ?? '',
        currency: free?.currency ?? '',
        amount: '',
        detail: '',
        detailHint: '',
        lines: '',
      },
    ])
  }

  return (
    <div className="space-y-2">
      <div>
        <Label>Custom price</Label>
        <p className="text-xs text-muted-foreground">
          Shown as written in place of the computed price. The most specific one for the option and
          currency shown wins.
        </p>
      </div>
      {value.map(draft => {
        const duplicate = value.some(
          other => other.key !== draft.key && scopeKey(other) === scopeKey(draft)
        )
        return (
          <div
            key={draft.key}
            className="space-y-2 rounded-md border-[0.5px] border-foreground/12 bg-card p-2.5"
          >
            <div className="flex items-center gap-2">
              <ScopeSelect
                label="Option"
                value={draft.option}
                anyLabel="Any option"
                items={withCurrent(
                  options.map(o => ({ value: o.alias, label: o.name })),
                  draft.option
                )}
                disabled={readOnly}
                onChange={option => update(draft.key, { option })}
              />
              <ScopeSelect
                label="Currency"
                value={draft.currency}
                anyLabel="Any currency"
                items={withCurrent(
                  currencies.map(c => ({ value: c, label: c })),
                  draft.currency
                )}
                disabled={readOnly}
                onChange={currency => update(draft.key, { currency })}
              />
              {!readOnly && (
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  className="ml-auto h-7 w-7 shrink-0"
                  aria-label="Remove this custom price"
                  onClick={() => onChange(value.filter(other => other.key !== draft.key))}
                >
                  <XIcon size={14} />
                </Button>
              )}
            </div>
            {duplicate && (
              <p className="text-xs text-destructive">
                Another custom price has this option and currency.
              </p>
            )}
            <div className="grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)] gap-2">
              <Input
                aria-label="Amount"
                value={draft.amount}
                maxLength={MAX_CUSTOM_AMOUNT_LENGTH}
                disabled={readOnly}
                placeholder="0.7%"
                onChange={e => update(draft.key, { amount: e.target.value })}
              />
              <Input
                aria-label="Under the amount"
                value={draft.detail}
                disabled={readOnly}
                placeholder="of what you invoice"
                onChange={e => update(draft.key, { detail: e.target.value })}
              />
            </div>
            <Input
              aria-label="Tooltip"
              value={draft.detailHint}
              disabled={readOnly || !draft.detail.trim()}
              placeholder="Tooltip on the line under the amount (optional)"
              onChange={e => update(draft.key, { detailHint: e.target.value })}
            />
            <Textarea
              aria-label="Lines below"
              value={draft.lines}
              rows={2}
              disabled={readOnly}
              placeholder={'Lines below, one per row (optional)\n+ €0.002 per extra event'}
              onChange={e => update(draft.key, { lines: e.target.value })}
            />
          </div>
        )
      })}
      {!readOnly && (
        <Button type="button" variant="outline" size="sm" onClick={add}>
          <PlusIcon size={14} className="mr-1" />
          Add a custom price
        </Button>
      )}
    </div>
  )
}

/** A saved scope the page no longer offers still reads, to be changed. */
const withCurrent = (items: { value: string; label: string }[], current: string) =>
  current && !items.some(item => item.value === current)
    ? [...items, { value: current, label: current }]
    : items

const ScopeSelect = ({
  label,
  value,
  anyLabel,
  items,
  disabled,
  onChange,
}: {
  label: string
  value: string
  anyLabel: string
  items: { value: string; label: string }[]
  disabled?: boolean
  onChange: (value: string) => void
}) => (
  <Select
    value={value || ANY}
    disabled={disabled}
    onValueChange={next => onChange(next === ANY ? '' : next)}
  >
    <SelectTrigger aria-label={label} className="h-7 w-auto min-w-28 text-xs">
      <SelectValue />
    </SelectTrigger>
    <SelectContent>
      <SelectItem value={ANY}>{anyLabel}</SelectItem>
      {items.map(item => (
        <SelectItem key={item.value} value={item.value}>
          {item.label}
        </SelectItem>
      ))}
    </SelectContent>
  </Select>
)
