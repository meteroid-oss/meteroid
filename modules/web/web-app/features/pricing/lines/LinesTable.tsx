import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
  Popover,
  PopoverContent,
  PopoverTrigger,
  cn,
  inlineLinkClassName,
} from '@md/ui'
import { Activity, Box, MoreVertical, Puzzle, Receipt, Users } from 'lucide-react'
import { Fragment, useState } from 'react'

import { KIND_LABELS } from '@/features/plans/charges/kinds'
import { formDataToPrice } from '@/features/pricing'
import { useCreditUnits } from '@/features/pricing/CreditUnitPriceFields'
import { percentBelow } from '@/features/pricing/configure/priceChoices'
import { Island, IslandRow } from '@/features/pricing/lines/Island'
import { addOnBilledPrice } from '@/features/pricing/lines/addOnPrice'
import { ROW_MENU } from '@/features/pricing/lines/editorStyles'
import { feeFigures } from '@/features/quotes/editor/lineFigures'
import { discountError } from '@/features/quotes/editor/quoteV2'
import {
  deriveFeeType,
  getComponentBillingLabel,
  getExampleQuantity,
  isComponentConfigured,
  planComponentDisplayPrice,
  requiresConfiguration,
} from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import {
  modelAmountRequest,
  quantityFigures,
  useModelAmounts,
  withModelAmount,
} from '@/features/subscriptions/pricecomponents/chargeFigures'
import { getPriceBillingLabel, priceToSubscriptionFee } from '@/lib/mapping/priceToSubscriptionFee'
import { formatCurrencyNoRounding, formatUsage } from '@/utils/numbers'

import type { ComponentFeeType } from '@/features/pricing'
import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { LineFigures } from '@/features/quotes/editor/lineFigures'
import type { DiscountedLine } from '@/features/quotes/editor/quotePreview'
import type {
  EditorLine,
  LineDetailState,
  LineKey,
  QuoteV2State,
} from '@/features/quotes/editor/quoteV2'
import type {
  PriceComponentsState,
  UsageExampleKey,
} from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import type { ExtraComponent } from '@/pages/tenants/subscription/create/state'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { Price } from '@/rpc/api/prices/v1/models_pb'
import type { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import type { Dispatch, ReactNode, SetStateAction } from 'react'

type Row =
  | { kind: 'component'; line: EditorLine; component: PriceComponent }
  | { kind: 'extra'; line: EditorLine; extra: ExtraComponent; index: number }
  | {
      kind: 'addOn'
      line: EditorLine
      addOnId: string
      quantity: number
      addOn?: AddOn
      selection: AddOnSelection
    }

interface RowCells {
  /** What it is, at the start of the row: seats, usage, an add-on, a one-time fee. */
  icon: ReactNode
  badge?: string
  cadence?: string
  /** A count worth showing (seats, an add-on's quantity, a quote's usage estimate). */
  quantity?: ReactNode
  /** The unit price as it bills (a fee, a seat, a unit). */
  figures?: LineFigures
  /** Opens the line in the "Configure price" panel; none when it is read only. */
  onConfigure?: () => void
  /** A custom price, in place of the plan's. */
  custom?: boolean
  /** The row menu's last entry: leave it out, or remove it; none when it is read only. */
  removeItem?: ReactNode
  needsConfiguration: boolean
  /** Priced from events: nothing of its own to discount. */
  usage?: boolean
  /** A plan charge: its plan price and the price it bills, a custom one under it read as off it. */
  plan?: { list?: Price; billed?: Price }
}

// What a plan charge is reads in its figures (per seat, metered); only levels and credits, whose
// figures don't say it, are named beside it.
const FEE_NOTES: Partial<Record<ComponentFeeType, string>> = {
  capacity: KIND_LABELS.levels,
  credit: KIND_LABELS.credit,
}

// Usage priced by dimension has no one quantity to show an example at.
const isExampleUsage = (price: Price | undefined) =>
  price?.pricing.case === 'usagePricing' &&
  price.pricing.value.model.case !== 'dimensionRates' &&
  price.pricing.value.model.case !== 'rateCard'

const NONE = <span className="text-muted-foreground">—</span>

/** A line opened in the "Configure price" panel. */
export type LineTarget =
  | { kind: 'component'; componentId: string }
  | { kind: 'extra'; index: number }
  | { kind: 'addOn'; addOnId: string }

export interface LinesTableActions {
  toggleRemoval: (componentId: string) => void
  configure: (target: LineTarget) => void
  removeExtra: (index: number) => void
  setExampleQuantity: (key: UsageExampleKey, quantity: string) => void
  removeAddOn: (addOnId: string) => void
}

/** A quote's own say over its lines: a description and a discount each, and their order. */
export interface LineDetails {
  v2: QuoteV2State
  setV2: Dispatch<SetStateAction<QuoteV2State>>
  /** Descriptions and order (an entitlement); the discount is always there. */
  lineEditing: boolean
  /** The discounted lines as the server prices them. */
  discounted: Map<LineKey, DiscountedLine>
}

interface LinesTableProps {
  currency: string
  planComponents: PriceComponent[]
  pricing: PriceComponentsState
  /** The priced lines, in the order the customer reads them. */
  lines: EditorLine[]
  addOns: AddOnSelection[]
  availableAddOns: AddOn[]
  /** The cadence the deal bills on: an add-on's price on it. */
  cadence?: BillingPeriod
  /** A quote's example usage, estimated; without it a usage line reads as metered. */
  exampleAmountByKey?: Map<string, string | undefined>
  /** A quote's descriptions, discounts and order; a subscription has none. */
  details?: LineDetails
  actions: LinesTableActions
  /** What the lines are priced on, in the rows' words. */
  subject?: 'quote' | 'subscription' | 'phase'
  /** Seats a later phase bills at least (by plan component): read "at least". */
  seatFloors?: string[]
  /** Fees of the start a later phase leaves out: rows to bring them back. */
  leftOutExtras?: { name: string; onUndo: () => void }[]
  /** Only prices and seats change (a phase switching plan): no line is left out. */
  onlyPrices?: boolean
  /** At the island's foot: what adds to the lines. */
  foot?: ReactNode
}

export const LinesTable = ({
  currency,
  planComponents,
  pricing,
  lines,
  addOns,
  availableAddOns,
  cadence,
  exampleAmountByKey,
  details,
  actions,
  subject = 'subscription',
  seatFloors = [],
  leftOutExtras = [],
  onlyPrices = false,
  foot,
}: LinesTableProps) => {
  const lineEditing = details?.lineEditing ?? false
  const creditUnits = useCreditUnits()
  // The rows whose description is open under them.
  const [openDetails, setOpenDetails] = useState<Set<string>>(() => new Set())
  const toggleDetails = (key: string) =>
    setOpenDetails(prev => {
      const next = new Set(prev)
      if (next.has(key)) next.delete(key)
      else next.add(key)
      return next
    })

  const usedExtras = new Set<number>()
  const rows: Row[] = lines.flatMap((line): Row[] => {
    const id = line.key.slice(2)
    switch (line.key.slice(0, 2)) {
      case 'c:': {
        const component = planComponents.find(c => c.id === id)
        return component ? [{ kind: 'component', line, component }] : []
      }
      case 'x:': {
        const index = pricing.components.extra.findIndex(
          (e, i) => e.name === id && !usedExtras.has(i)
        )
        if (index === -1) return []
        usedExtras.add(index)
        return [{ kind: 'extra', line, extra: pricing.components.extra[index], index }]
      }
      default: {
        const selection = addOns.find(a => a.addOnId === id)
        if (!selection) return []
        return [
          {
            kind: 'addOn',
            line,
            addOnId: id,
            quantity: selection.quantity ?? 1,
            addOn: availableAddOns.find(a => a.id === id),
            selection,
          },
        ]
      }
    }
  })
  const excluded = planComponents.filter(c => pricing.components.removed.includes(c.id))

  const updateLine = (key: string, patch: Partial<LineDetailState>) =>
    details?.setV2(prev => {
      const current = prev.lineDetails[key] ?? { description: '', discountPercent: '' }
      return { ...prev, lineDetails: { ...prev.lineDetails, [key]: { ...current, ...patch } } }
    })

  const move = (index: number, offset: -1 | 1) => {
    const order = rows.map(r => r.line.key)
    const target = index + offset
    ;[order[index], order[target]] = [order[target], order[index]]
    details?.setV2(prev => ({ ...prev, lineOrder: order }))
  }

  // The price each component and extra row bills, at its seat count.
  const pricedRows = rows.map((row, index): { key: string; price?: Price; seats?: number } => {
    const key = `${row.line.key}#${index}`
    if (row.kind === 'component') {
      const { component } = row
      const override = pricing.components.overridden.find(o => o.componentId === component.id)
      const configuration = pricing.components.parameterized.find(
        p => p.componentId === component.id
      )
      const price = planComponentDisplayPrice(component, configuration, override, currency)
      const seats =
        deriveFeeType(component) === 'slot' ? configuration?.initialSlotCount : undefined
      return { key, price, seats }
    }
    if (row.kind === 'extra') {
      return { key, price: formDataToPrice(row.extra.feeType, row.extra.formData, currency) }
    }
    return { key, price: undefined }
  })
  // A count priced by a model (seat tiers, packages) has no single rate: the server prices it.
  const amounts = useModelAmounts(
    pricedRows.flatMap(({ key, price, seats }) =>
      price ? modelAmountRequest(key, quantityFigures(price, { seats })) : []
    ),
    currency
  )

  // Add-ons (no key) keep the figures of their fee.
  const figuresOf = (
    price: Price | undefined,
    key?: string,
    seats?: number
  ): LineFigures | undefined => {
    if (!price) return undefined
    const quantified = key ? quantityFigures(price, { seats }) : undefined
    if (key && quantified) {
      const { unitPrice, amount, quantity, inWords } = withModelAmount(quantified, amounts, key)!
      return { unitPrice, amount, quantity, inWords }
    }
    return feeFigures(
      priceToSubscriptionFee(price, { initialSlotCount: seats, creditUnits }),
      currency,
      creditUnits
    )
  }

  // A quote shows usage at an example quantity, its estimate under it; elsewhere it is metered.
  const usageQuantity = (key: UsageExampleKey, name: string): ReactNode | undefined => {
    if (!exampleAmountByKey) return undefined
    const amount = exampleAmountByKey.get(key.componentId ?? key.name ?? '')
    const quantity = getExampleQuantity(pricing, key)
    return (
      <div className="flex flex-col items-end">
        <QtyEdit
          label={`${name}: example quantity shown on the quote`}
          value={quantity}
          hint="An example the quote shows its estimate at; usage bills as metered."
          onChange={value => actions.setExampleQuantity(key, value)}
        >
          {quantity.trim() ? (
            <>
              {formatUsage(Number(quantity))}
              <span className="text-muted-foreground"> est.</span>
            </>
          ) : (
            <span className="text-muted-foreground">Add an estimate</span>
          )}
        </QtyEdit>
        {quantity.trim() !== '' && amount && (
          <span className="text-xs text-muted-foreground">
            ≈ {formatCurrencyNoRounding(amount, currency)}
          </span>
        )}
      </div>
    )
  }

  // A fixed count other than one (a package of units) shows; one of a fee goes without saying.
  const fixedQuantity = (figures: LineFigures | undefined) =>
    figures?.quantity !== undefined && figures.quantity !== 1 ? (
      <span>× {formatUsage(figures.quantity)}</span>
    ) : undefined

  const componentCells = (component: PriceComponent, key: string): RowCells => {
    const override = pricing.components.overridden.find(o => o.componentId === component.id)
    const configuration = pricing.components.parameterized.find(p => p.componentId === component.id)
    const feeType = deriveFeeType(component)
    const configurable = requiresConfiguration(component, pricing)
    const needsConfiguration = configurable && !isComponentConfigured(component, pricing)
    const price = planComponentDisplayPrice(component, configuration, override, currency)
    const seats = feeType === 'slot' ? configuration?.initialSlotCount : undefined
    const figures = figuresOf(price, key, seats)
    const name = override?.name || component.name

    let quantity: ReactNode | undefined = fixedQuantity(figures)

    // What the deal holds of it, read out: seats and the level are set in the panel. A custom seat
    // price still bills the seats set there.
    if (feeType === 'slot') {
      const count = configuration?.initialSlotCount
      quantity =
        count === undefined ? (
          <span className="text-warning">Set seats</span>
        ) : (
          <span>
            {seatFloors.includes(component.id) && (
              <span className="text-muted-foreground">at least </span>
            )}
            {count}
            <span className="text-muted-foreground"> {count === 1 ? 'seat' : 'seats'}</span>
          </span>
        )
    } else if (
      feeType === 'capacity' &&
      configurable &&
      configuration?.committedCapacity === undefined
    ) {
      quantity = <span className="text-warning">Choose a level</span>
    } else if (price?.pricing.case === 'capacityPricing') {
      quantity = (
        <span className="text-muted-foreground">
          {formatUsage(Number(price.pricing.value.included))} incl.
        </span>
      )
    } else if (feeType === 'usage') {
      quantity = isExampleUsage(price)
        ? usageQuantity({ componentId: component.id }, name)
        : undefined
    }

    return {
      icon: feeType === 'slot' ? <Users /> : feeType === 'usage' ? <Activity /> : <Box />,
      usage: feeType === 'usage',
      plan: {
        list: planComponentDisplayPrice(component, configuration, undefined, currency),
        billed: price,
      },
      badge: FEE_NOTES[feeType],
      cadence: getComponentBillingLabel(component),
      quantity,
      figures,
      onConfigure: () => actions.configure({ kind: 'component', componentId: component.id }),
      custom: Boolean(override),
      needsConfiguration,
      removeItem: onlyPrices ? undefined : (
        <DropdownMenuItem onSelect={() => actions.toggleRemoval(component.id)}>
          Leave out of this {subject}
        </DropdownMenuItem>
      ),
    }
  }

  const extraCells = (extra: ExtraComponent, index: number, key: string): RowCells => {
    const price = formDataToPrice(extra.feeType, extra.formData, currency)
    const figures = figuresOf(price, key)
    const usage = price?.pricing.case === 'usagePricing'
    const quantity = usage
      ? usageQuantity({ name: extra.name }, extra.name)
      : fixedQuantity(figures)
    const once = price?.pricing.case === 'oneTimePricing'
    return {
      icon: usage ? <Activity /> : once ? <Receipt /> : <Box />,
      usage,
      badge: 'Added fee',
      cadence: getPriceBillingLabel(price),
      quantity,
      figures,
      onConfigure: () => actions.configure({ kind: 'extra', index }),
      needsConfiguration: false,
      removeItem: (
        <DropdownMenuItem
          className="text-destructive focus:text-destructive"
          onSelect={() => actions.removeExtra(index)}
        >
          Remove
        </DropdownMenuItem>
      ),
    }
  }

  const addOnCells = (row: Extract<Row, { kind: 'addOn' }>): RowCells => {
    const { addOn, quantity, addOnId, selection } = row
    // Its price in the deal's currency and cadence, or its own on a subscription.
    const price = addOn && addOnBilledPrice(addOn, selection, currency, cadence)
    const figures = figuresOf(price)

    return {
      icon: <Puzzle />,
      badge: 'Add-on',
      cadence: price ? getPriceBillingLabel(price) : undefined,
      quantity: quantity !== 1 ? <span className="tabular-nums">× {quantity}</span> : undefined,
      figures,
      custom: Boolean(selection.priceOverride),
      onConfigure: () => actions.configure({ kind: 'addOn', addOnId }),
      needsConfiguration: false,
      removeItem: (
        <DropdownMenuItem
          className="text-destructive focus:text-destructive"
          onSelect={() => actions.removeAddOn(addOnId)}
        >
          Remove the add-on
        </DropdownMenuItem>
      ),
    }
  }

  // What a discounted line's unit bills, from the server's discounted fee.
  const discountedPrice = (line: DiscountedLine): string | undefined =>
    line.fee ? feeFigures(line.fee, currency, creditUnits).unitPrice : undefined

  const renderRow = (row: Row, index: number) => {
    const key = pricedRows[index].key
    const cells =
      row.kind === 'component'
        ? componentCells(row.component, key)
        : row.kind === 'extra'
          ? extraCells(row.extra, row.index, key)
          : addOnCells(row)
    const name =
      row.kind === 'component'
        ? pricing.components.overridden.find(o => o.componentId === row.component.id)?.name ||
          row.line.name
        : row.line.name
    const detail = details?.v2.lineDetails[row.line.key]
    const description = detail?.description ?? ''
    const descriptionOpen = lineEditing && openDetails.has(row.line.key)
    const discountValue = (detail?.discountPercent ?? '').trim()
    // Until the server prices the discount as set, the line reads at its list price.
    const priced = details?.discounted.get(row.line.key)
    const netPrice =
      priced &&
      discountValue &&
      !discountError(discountValue) &&
      Number(priced.discountPercent) === Number(discountValue)
        ? discountedPrice(priced)
        : undefined
    const unitPrice = cells.figures?.unitPrice
    const priceText = unitPrice ? (
      <PriceText text={netPrice ?? unitPrice} cadence={cells.usage ? undefined : cells.cadence} />
    ) : (
      NONE
    )

    // A discount: the quote's own on the line, or a subscription's kept as a custom price under
    // the plan's, read as off it.
    const asPrice =
      !details && cells.plan && oneAmount(cells.plan.list)
        ? percentBelow(oneAmount(cells.plan.list), oneAmount(cells.plan.billed))
        : undefined
    const percent = details ? discountValue : (asPrice ?? '')
    const listPrice = netPrice
      ? unitPrice
      : asPrice && cells.plan?.list
        ? (quantityFigures(cells.plan.list)?.unitPrice ?? figuresOf(cells.plan.list)?.unitPrice)
        : undefined

    const meta = [
      cells.cadence,
      cells.badge,
      percent ? `${percent}% off` : undefined,
      cells.custom && !percent ? 'Custom price' : undefined,
      cells.needsConfiguration ? 'Needs a quantity' : undefined,
    ]
      .filter(Boolean)
      .join(' · ')

    return (
      <Fragment key={`${row.line.key}#${index}`}>
        <IslandRow
          onActivate={cells.onConfigure}
          icon={cells.icon}
          title={<span title={name}>{name}</span>}
          meta={
            <>
              {meta}
              {description && !descriptionOpen && (
                <span className="text-muted-foreground/80" title={description}>
                  {meta ? ' · ' : ''}
                  {description}
                </span>
              )}
            </>
          }
        >
          {cells.quantity}
          {listPrice && (
            <span className="text-faint-foreground line-through">
              <PriceText text={listPrice} cadence={cells.cadence} />
            </span>
          )}
          {/* The price opens the line's panel: dotted, as an editable figure. */}
          {cells.onConfigure ? (
            <button
              type="button"
              onClick={cells.onConfigure}
              title={cells.figures?.detail || undefined}
              className={cn(
                inlineLinkClassName,
                cells.figures?.inWords && 'text-xs text-muted-foreground'
              )}
              aria-label={`Configure the price of ${name}`}
            >
              {priceText}
            </button>
          ) : (
            <span
              title={cells.figures?.detail || undefined}
              className={cn(cells.figures?.inWords && 'text-xs text-muted-foreground')}
            >
              {priceText}
            </span>
          )}
          {(lineEditing || cells.removeItem) && (
          <LineMenu label={name}>
            {lineEditing && (
              <>
                <DropdownMenuItem onSelect={() => toggleDetails(row.line.key)}>
                  {descriptionOpen
                    ? 'Hide description'
                    : description
                      ? 'Edit description'
                      : 'Add description'}
                </DropdownMenuItem>
                <DropdownMenuItem disabled={index === 0} onSelect={() => move(index, -1)}>
                  Move up
                </DropdownMenuItem>
                <DropdownMenuItem
                  disabled={index === rows.length - 1}
                  onSelect={() => move(index, 1)}
                >
                  Move down
                </DropdownMenuItem>
                <DropdownMenuSeparator />
              </>
            )}
            {cells.removeItem}
          </LineMenu>
          )}
        </IslandRow>

        {/* What the customer reads under the line: opened from the menu. */}
        {descriptionOpen && (
          <div className="px-3.5 pb-3">
            <DetailsDescription
              name={name}
              value={description}
              onCommit={value => updateLine(row.line.key, { description: value })}
            />
          </div>
        )}
      </Fragment>
    )
  }

  const leftOut = `Left out of this ${subject}`

  return (
    // The lines as an island of rows: each its icon, its name over what it is, its figures and
    // its menu on the right; what adds to them at its foot.
    <Island>
      {rows.map(renderRow)}
      {rows.length === 0 && excluded.length === 0 && leftOutExtras.length === 0 && (
        <p className="border-t-[0.5px] border-foreground/[0.08] px-4 py-5 text-center text-muted-foreground">
          No lines yet.
        </p>
      )}
      {excluded.map(component => (
        <IslandRow
          key={`excluded-${component.id}`}
          icon={<Box />}
          title={component.name}
          meta={leftOut}
          muted
        >
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={() => actions.toggleRemoval(component.id)}
          >
            Undo
          </Button>
        </IslandRow>
      ))}
      {leftOutExtras.map(extra => (
        <IslandRow
          key={`left-out-${extra.name}`}
          icon={<Box />}
          title={extra.name}
          meta={leftOut}
          muted
        >
          <Button type="button" variant="ghost" size="sm" onClick={extra.onUndo}>
            Undo
          </Button>
        </IslandRow>
      ))}
      {foot}
    </Island>
  )
}

/** A price's one amount (a flat fee, a price per seat); none for other models. */
export const oneAmount = (price: Price | undefined): string | undefined => {
  switch (price?.pricing.case) {
    case 'ratePricing':
      return price.pricing.value.rate || undefined
    case 'slotPricing':
      return price.pricing.value.unitRate || undefined
    default:
      return undefined
  }
}

// The figure, then what it is per: "$25.00| per seat", "$0.002| per unit", "$1,490| / year".
const PER = /^(.*?\d\S*)(\s+(?:per|\/|a|an|each|every|once|forever|incl\.?)\b.*|\s+\/.*)$/i

/** The period a recurring fee bills, from its cadence in words: "month", "year"; none for once. */
export const periodWord = (cadence?: string): string | undefined => {
  if (!cadence) return undefined
  if (/semi|half|6 months/i.test(cadence)) return 'half-year'
  if (/quarter|3 months/i.test(cadence)) return 'quarter'
  if (/annual|year/i.test(cadence)) return 'year'
  if (/month/i.test(cadence)) return 'month'
  return undefined
}

/**
 * A price as the deal's rows read it: its figure, then what it is per, quieter, in one form:
 * "/ seat", "/ unit", or for a fee with nothing of its own the period it bills ("/ month").
 */
export const splitPrice = (text: string, cadence?: string) => {
  const parts = PER.exec(text)
  const per = parts?.[2].trim().replace(/^per\s+/i, '/ ')
  const period = periodWord(cadence)
  return {
    figure: parts ? parts[1] : text,
    per: per ?? (period ? `/ ${period}` : undefined),
  }
}

/** A price as its figure, in the row's ink, and what it is per, quieter. */
export const PriceText = ({ text, cadence }: { text: string; cadence?: string }) => {
  const { figure, per } = splitPrice(text, cadence)
  return (
    <>
      {figure}
      {per && <span className="text-muted-foreground"> {per}</span>}
    </>
  )
}

// The row's actions behind a quiet ⋮: no fill until hovered or open.
const LineMenu = ({ label, children }: { label: string; children: ReactNode }) => (
  <DropdownMenu modal={false}>
    <DropdownMenuTrigger asChild>
      <button type="button" aria-label={`Options for ${label}`} className={ROW_MENU}>
        <MoreVertical size={14} />
      </button>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="end">{children}</DropdownMenuContent>
  </DropdownMenu>
)

/**
 * A line's description in its details row: edited in place, saved each time it loses focus or
 * on Enter; Escape puts back what was saved. Opened from the row menu, it takes the focus.
 */
const DetailsDescription = ({
  name,
  value,
  onCommit,
}: {
  name: string
  value: string
  onCommit: (value: string) => void
}) => {
  const [draft, setDraft] = useState(value)
  return (
    <Input
      autoFocus
      value={draft}
      onChange={e => setDraft(e.target.value)}
      onBlur={() => {
        if (draft !== value) onCommit(draft)
      }}
      onKeyDown={e => {
        if (e.key === 'Enter') {
          e.preventDefault()
          e.currentTarget.blur()
        } else if (e.key === 'Escape') {
          e.preventDefault()
          setDraft(value)
        }
      }}
      placeholder="Description shown under the line"
      aria-label={`${name} description`}
      className="h-7 text-xs"
    />
  )
}

/**
 * A row's count, as its price: the figure in the row's ink, what it counts quieter, a dotted line
 * under it; a small popover sets it. No field in the row.
 */
const QtyEdit = ({
  label,
  value,
  onChange,
  whole = false,
  min = 0,
  max,
  hint,
  children,
}: {
  label: string
  value: string
  onChange: (value: string) => void
  /** Whole numbers only (seats, add-ons). */
  whole?: boolean
  min?: number
  max?: number
  hint?: string
  children: ReactNode
}) => {
  const [open, setOpen] = useState(false)
  const [draft, setDraft] = useState(value)
  const number = Number(draft)
  const invalid =
    draft.trim() !== '' &&
    (!Number.isFinite(number) ||
      number < min ||
      (max !== undefined && number > max) ||
      (whole && !Number.isInteger(number)))
  return (
    <Popover
      open={open}
      onOpenChange={next => {
        setOpen(next)
        if (next) setDraft(value)
      }}
    >
      <PopoverTrigger asChild>
        <button
          type="button"
          aria-label={label}
          className={cn(inlineLinkClassName, 'tabular-nums')}
        >
          {children}
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-56 p-3">
        <form
          className="flex flex-col gap-2"
          onSubmit={e => {
            // In a portal, but React bubbles the submit to the page's own form.
            e.preventDefault()
            e.stopPropagation()
            if (invalid) return
            onChange(draft.trim())
            setOpen(false)
          }}
        >
          <Input
            autoFocus
            inputMode={whole ? 'numeric' : 'decimal'}
            value={draft}
            onChange={e => setDraft(e.target.value)}
            aria-label={label}
            aria-invalid={invalid}
            className="h-8"
          />
          {max !== undefined && <p className="text-xs text-muted-foreground">At most {max}.</p>}
          {hint && <p className="text-xs text-muted-foreground">{hint}</p>}
          <div className="flex justify-end">
            <Button type="submit" variant="secondary" size="sm" disabled={invalid}>
              Set
            </Button>
          </div>
        </form>
      </PopoverContent>
    </Popover>
  )
}

/** A plan charge's unit price at its plan price, in the deal's words ("$0.002 per unit"); none if it has no one. */
export const componentUnitPrice = (
  component: PriceComponent,
  currency: string
): string | undefined => {
  const price = planComponentDisplayPrice(component, undefined, undefined, currency)
  return price ? feeFigures(priceToSubscriptionFee(price, {}), currency).unitPrice : undefined
}
