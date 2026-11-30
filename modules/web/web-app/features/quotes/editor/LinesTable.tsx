import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  cn,
} from '@md/ui'
import { Minus, MoreHorizontal, Plus, Undo2, X } from 'lucide-react'
import { Fragment, useState } from 'react'

import { RowActionButton } from '@/components/RowActionButton'
import { QuantityField } from '@/components/table/QuantityField'
import { framedTable } from '@/features/customers/cards/ContainedTableSection'
import { KIND_LABELS } from '@/features/plans/charges/kinds'
import { formDataToPrice } from '@/features/pricing'
import { useCreditUnits } from '@/features/pricing/CreditUnitPriceFields'
import { feeFigures } from '@/features/quotes/editor/lineFigures'
import { discountError } from '@/features/quotes/editor/quoteV2'
import {
  ComponentConfigurationFields,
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
import type {
  ComponentParameterization,
  ExtraComponent,
} from '@/pages/tenants/subscription/create/state'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { Price } from '@/rpc/api/prices/v1/models_pb'
import type { Dispatch, ReactNode, SetStateAction } from 'react'

type Row =
  | { kind: 'component'; line: EditorLine; component: PriceComponent }
  | { kind: 'extra'; line: EditorLine; extra: ExtraComponent; index: number }
  | { kind: 'addOn'; line: EditorLine; addOnId: string; quantity: number; addOn?: AddOn }

interface RowCells {
  badge?: string
  cadence?: string
  quantity: ReactNode
  price: ReactNode
  amount: ReactNode
  /** The unit price, when it says more than the amount (a seat, a unit): under it when narrow. */
  unitNote?: string
  /** The kind's own entries of the row menu. */
  menuItems: ReactNode
  needsConfiguration: boolean
  /** The amount is a usage example's estimate. */
  usage?: boolean
}

// What a line charges for, as the plan editor names it; a fixed fee needs no badge.
const FEE_BADGES: Partial<Record<ComponentFeeType, string>> = {
  slot: KIND_LABELS.seat,
  usage: KIND_LABELS.usage,
  capacity: KIND_LABELS.levels,
  credit: KIND_LABELS.credit,
}

// Usage priced by dimension has no one quantity to show an example at.
const isExampleUsage = (price: Price | undefined) =>
  price?.pricing.case === 'usagePricing' &&
  price.pricing.value.model.case !== 'dimensionRates' &&
  price.pricing.value.model.case !== 'rateCard'

const NONE = <span className="text-muted-foreground">—</span>

/**
 * A row's action button, quiet: no fill until hovered or open, its icon muted. Square (28px) in
 * the actions column, which leaves it room beside the table's 16px inset.
 */
const SUBTLE_ROW_ACTION =
  'shrink-0 !bg-transparent shadow-none hover:!bg-foreground/[0.06] data-[state=open]:!bg-foreground/[0.06] data-[state=open]:text-foreground'

const unitNoteOf = (figures: LineFigures | undefined) =>
  figures && figures.unitPrice !== figures.amount ? figures.unitPrice : undefined

// Line · Quantity · Price · Amount · menu: what a row spans (the Price column too when hidden).
const COLUMN_COUNT = 5

/**
 * The Price column shows once the line keeps ~200px beside it (39rem: the form beside the
 * preview at 1440px). Narrower, it collapses to no width (it stays a column, so rows spanning
 * the table keep their count) and a row's unit price reads under its amount; below the table's
 * minimum width (the line's 200px and the numbers) it scrolls sideways.
 */
const PRICE_HEAD = 'w-0 !px-0 @min-[39rem]/lines:w-28 @min-[39rem]/lines:!px-2.5'
const PRICE_CELL = '!px-0 @min-[39rem]/lines:!px-2.5'
const PRICE_CONTENT = 'hidden @min-[39rem]/lines:block'
const PRICE_UNDER_AMOUNT = '@min-[39rem]/lines:hidden'

// Every cell's first line is this tall, so text and inputs share a baseline across the row.
const FirstLine = ({ className, children }: { className?: string; children: ReactNode }) => (
  <div className={cn('flex min-h-7 items-center', className)}>{children}</div>
)

export interface LinesTableActions {
  toggleRemoval: (componentId: string) => void
  updateConfiguration: (componentId: string, config: Partial<ComponentParameterization>) => void
  startOverride: (componentId: string) => void
  removeOverride: (componentId: string) => void
  editExtra: (index: number) => void
  removeExtra: (index: number) => void
  setExampleQuantity: (key: UsageExampleKey, quantity: string) => void
  setAddOnQuantity: (addOnId: string, quantity: number) => void
  removeAddOn: (addOnId: string) => void
}

interface LinesTableProps {
  currency: string
  planComponents: PriceComponent[]
  pricing: PriceComponentsState
  /** The priced lines, in the order the customer reads them. */
  lines: EditorLine[]
  addOns: { addOnId: string; quantity?: number }[]
  availableAddOns: AddOn[]
  exampleAmountByKey: Map<string, string | undefined>
  v2: QuoteV2State
  setV2: Dispatch<SetStateAction<QuoteV2State>>
  /** Descriptions and order; without it the lines read as priced. */
  lineEditing: boolean
  /** The discounted lines as the server prices them. */
  discounted: Map<LineKey, DiscountedLine>
  actions: LinesTableActions
  /** Rows after the lines, in the table's own columns: the coupons applied. */
  discounts?: DiscountRow[]
  /** Under the table, inside the frame: the minimum, the add actions. */
  bands?: ReactNode
}

export interface DiscountRow {
  key: string
  icon: ReactNode
  /** The coupon's code. */
  name: string
  /** What it gives, e.g. "20% off". */
  gives?: string
  onRemove: () => void
}

export const LinesTable = ({
  currency,
  planComponents,
  pricing,
  lines,
  addOns,
  availableAddOns,
  exampleAmountByKey,
  v2,
  setV2,
  lineEditing,
  discounted,
  actions,
  discounts = [],
  bands,
}: LinesTableProps) => {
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
          },
        ]
      }
    }
  })
  const excluded = planComponents.filter(c => pricing.components.removed.includes(c.id))

  const updateLine = (key: string, patch: Partial<LineDetailState>) =>
    setV2(prev => {
      const current = prev.lineDetails[key] ?? { description: '', discountPercent: '' }
      return { ...prev, lineDetails: { ...prev.lineDetails, [key]: { ...current, ...patch } } }
    })

  const move = (index: number, offset: -1 | 1) => {
    const order = rows.map(r => r.line.key)
    const target = index + offset
    ;[order[index], order[target]] = [order[target], order[index]]
    setV2(prev => ({ ...prev, lineOrder: order }))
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

  const priceCell = (figures: LineFigures | undefined, custom = false) => (
    <FirstLine className={cn('justify-end gap-1.5', !figures?.inWords && 'whitespace-nowrap')}>
      {custom && (
        <Badge variant="secondary" size="sm" className="shrink-0 font-normal">
          Custom
        </Badge>
      )}
      {figures ? (
        <span
          title={figures.detail || undefined}
          className={cn(figures.inWords && 'text-right text-xs text-muted-foreground')}
        >
          {figures.unitPrice}
        </span>
      ) : (
        NONE
      )}
    </FirstLine>
  )

  const exampleCells = (key: UsageExampleKey, name: string) => {
    const amount = exampleAmountByKey.get(key.componentId ?? key.name ?? '')
    const quantity = getExampleQuantity(pricing, key)
    return {
      quantity: (
        <ExampleQuantity
          name={name}
          quantity={quantity}
          onChange={value => actions.setExampleQuantity(key, value)}
        />
      ),
      amount:
        quantity.trim() !== '' && amount ? (
          <span className="text-muted-foreground">
            ≈ {formatCurrencyNoRounding(amount, currency)}
          </span>
        ) : (
          NONE
        ),
    }
  }

  const fixedQuantity = (figures: LineFigures | undefined) =>
    figures?.quantity !== undefined ? <span>{formatUsage(figures.quantity)}</span> : NONE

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

    let quantity: ReactNode = fixedQuantity(figures)
    let amount: ReactNode = figures?.amount ?? NONE

    // A custom seat price still bills the seats set here.
    if (feeType === 'slot') {
      quantity = (
        <SeatQuantity
          name={name}
          value={configuration?.initialSlotCount}
          invalid={needsConfiguration}
          onChange={count => actions.updateConfiguration(component.id, { initialSlotCount: count })}
        />
      )
    } else if (feeType === 'capacity' && configurable) {
      quantity = (
        <div className="w-full">
          <ComponentConfigurationFields
            component={component}
            configuration={configuration}
            currency={currency}
            onUpdateConfiguration={config => actions.updateConfiguration(component.id, config)}
          />
        </div>
      )
    } else if (price?.pricing.case === 'capacityPricing') {
      quantity = (
        <span className="text-muted-foreground">
          {formatUsage(Number(price.pricing.value.included))} incl.
        </span>
      )
    } else if (isExampleUsage(price)) {
      const example = exampleCells({ componentId: component.id }, name)
      quantity = example.quantity
      amount = example.amount
    }

    return {
      usage: isExampleUsage(price),
      badge: FEE_BADGES[feeType],
      cadence: getComponentBillingLabel(component),
      quantity,
      price: priceCell(figures, Boolean(override)),
      unitNote: unitNoteOf(figures),
      amount,
      needsConfiguration,
      menuItems: (
        <>
          <DropdownMenuItem onSelect={() => actions.startOverride(component.id)}>
            {override ? 'Edit custom price' : 'Override price'}
          </DropdownMenuItem>
          {override && (
            <DropdownMenuItem onSelect={() => actions.removeOverride(component.id)}>
              Reset to plan price
            </DropdownMenuItem>
          )}
          <DropdownMenuSeparator />
          <DropdownMenuItem
            className="text-destructive focus:text-destructive"
            onSelect={() => actions.toggleRemoval(component.id)}
          >
            Exclude
          </DropdownMenuItem>
        </>
      ),
    }
  }

  const extraCells = (extra: ExtraComponent, index: number, key: string): RowCells => {
    const price = formDataToPrice(extra.feeType, extra.formData, currency)
    const figures = figuresOf(price, key)
    let quantity: ReactNode = fixedQuantity(figures)
    let amount: ReactNode = figures?.amount ?? NONE
    if (isExampleUsage(price)) {
      const example = exampleCells({ name: extra.name }, extra.name)
      quantity = example.quantity
      amount = example.amount
    }
    return {
      usage: isExampleUsage(price),
      badge: 'Extra',
      cadence: getPriceBillingLabel(price),
      quantity,
      price: priceCell(figures),
      unitNote: unitNoteOf(figures),
      amount,
      needsConfiguration: false,
      menuItems: (
        <>
          <DropdownMenuItem onSelect={() => actions.editExtra(index)}>Edit</DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            className="text-destructive focus:text-destructive"
            onSelect={() => actions.removeExtra(index)}
          >
            Remove
          </DropdownMenuItem>
        </>
      ),
    }
  }

  const addOnCells = (row: Extract<Row, { kind: 'addOn' }>): RowCells => {
    const { addOn, quantity, addOnId, line } = row
    const figures = figuresOf(addOn?.price)
    const maxInstances = addOn?.maxInstancesPerSubscription ?? null
    const supportsMultiple = maxInstances === null || maxInstances > 1
    // A quantity above one reads as the add-on selector always showed it, not as a computed sum.
    const amount = !figures?.amount ? (
      NONE
    ) : quantity > 1 ? (
      <span className="text-muted-foreground">
        {quantity} × {figures.amount}
      </span>
    ) : (
      figures.amount
    )

    return {
      badge: 'Add-on',
      cadence: addOn?.price ? getPriceBillingLabel(addOn.price) : undefined,
      quantity:
        addOn && supportsMultiple ? (
          <div className="flex items-center">
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="h-7 w-7"
              disabled={quantity <= 1}
              onClick={() => actions.setAddOnQuantity(addOnId, quantity - 1)}
              aria-label={`Fewer ${line.name}`}
            >
              <Minus className="h-3 w-3" />
            </Button>
            <span className="w-6 text-center tabular-nums" aria-live="polite">
              {quantity}
            </span>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="h-7 w-7"
              disabled={maxInstances !== null && quantity >= maxInstances}
              onClick={() => actions.setAddOnQuantity(addOnId, quantity + 1)}
              aria-label={`More ${line.name}`}
            >
              <Plus className="h-3 w-3" />
            </Button>
          </div>
        ) : (
          <span className="tabular-nums">{quantity}</span>
        ),
      price: priceCell(figures),
      unitNote: unitNoteOf(figures),
      amount,
      needsConfiguration: false,
      menuItems: (
        <>
          <DropdownMenuItem
            className="text-destructive focus:text-destructive"
            onSelect={() => actions.removeAddOn(addOnId)}
          >
            Remove
          </DropdownMenuItem>
        </>
      ),
    }
  }

  // What a discounted line bills, from the server's discounted fee; undefined: nothing to show.
  const discountedAmount = (row: Row, cells: RowCells, line: DiscountedLine): ReactNode => {
    if (cells.usage) {
      return line.exampleUsageAmount ? (
        <span className="text-muted-foreground">
          ≈ {formatCurrencyNoRounding(line.exampleUsageAmount, currency)}
        </span>
      ) : undefined
    }
    const amount = line.fee && feeFigures(line.fee, currency, creditUnits).amount
    if (!amount) return undefined
    return row.kind === 'addOn' && row.quantity > 1 ? (
      <span className="text-muted-foreground">
        {row.quantity} × {amount}
      </span>
    ) : (
      amount
    )
  }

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
    const detail = v2.lineDetails[row.line.key]
    const description = detail?.description ?? ''
    const descriptionOpen = lineEditing && openDetails.has(row.line.key)
    const discountValue = (detail?.discountPercent ?? '').trim()
    // Until the server prices the discount as set, the line reads at its list price.
    const priced = discounted.get(row.line.key)
    const netAmount =
      priced &&
      discountValue &&
      !discountError(discountValue) &&
      Number(priced.discountPercent) === Number(discountValue)
        ? discountedAmount(row, cells, priced)
        : undefined

    return (
      <Fragment key={`${row.line.key}#${index}`}>
        <TableRow
          className={cn(
            'group',
            cells.needsConfiguration && 'bg-warning/5',
            descriptionOpen && 'border-b-0'
          )}
        >
          <TableCell className="py-2.5 align-top">
            {/* The name and what it is on one line (the name cut short, whole in its tooltip);
                how it bills under it, then the description the customer reads. */}
            <FirstLine className="min-w-0">
              <span className="truncate font-medium text-foreground" title={name}>
                {name}
              </span>
            </FirstLine>
            {(cells.badge || cells.cadence) && (
              <div className="flex min-w-0 items-center gap-2">
                {cells.badge && (
                  <Badge variant="secondary" size="sm" className="shrink-0 font-normal">
                    {cells.badge}
                  </Badge>
                )}
                {cells.cadence && (
                  <span className="truncate text-xs text-muted-foreground" title={cells.cadence}>
                    {cells.cadence}
                  </span>
                )}
              </div>
            )}
            {description && !descriptionOpen && (
              <p className="truncate text-xs text-muted-foreground/80" title={description}>
                {description}
              </p>
            )}
          </TableCell>
          <TableCell className="py-2.5 align-top">
            <FirstLine>{cells.quantity}</FirstLine>
          </TableCell>
          <TableCell className={cn('py-2.5 text-right align-top', PRICE_CELL)}>
            <div className={PRICE_CONTENT}>{cells.price}</div>
          </TableCell>
          <TableCell className="py-2.5 text-right align-top">
            <FirstLine className="justify-end whitespace-nowrap tabular-nums">
              {netAmount ?? cells.amount}
            </FirstLine>
            {netAmount !== undefined && (
              <div className="whitespace-nowrap text-xs tabular-nums text-muted-foreground line-through">
                {cells.amount}
              </div>
            )}
            {/* Without the Price column, the unit price under the amount. */}
            {cells.unitNote && (
              <p
                className={cn('truncate text-xs text-muted-foreground', PRICE_UNDER_AMOUNT)}
                title={cells.unitNote}
              >
                {cells.unitNote}
              </p>
            )}
          </TableCell>
          <TableCell className="py-2.5 align-top">
            <FirstLine className="justify-end">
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
                {cells.menuItems}
              </LineMenu>
            </FirstLine>
          </TableCell>
        </TableRow>

        {/* What the customer reads under the line: opened from the menu. */}
        {descriptionOpen && (
          <TableRow
            className={cn('hover:bg-transparent', cells.needsConfiguration && 'bg-warning/5')}
          >
            <TableCell colSpan={COLUMN_COUNT} className="pb-3 pt-0">
              <DetailsDescription
                name={name}
                value={description}
                onCommit={value => updateLine(row.line.key, { description: value })}
              />
            </TableCell>
          </TableRow>
        )}
      </Fragment>
    )
  }

  return (
    // The table in its frame, as Settings sets them (and the new subscription's pricing), in one
    // frame with what goes under the rows. Its columns are fixed and the line takes what the
    // numbers leave; the Price column folds under the amount when the frame is narrow, and below
    // the table's minimum width it scrolls sideways rather than crushing the line names.
    <div className={cn('@container/lines', framedTable)}>
      <div className="overflow-x-auto">
        <Table className="min-w-[32rem] table-fixed">
          <TableHeader>
            <TableRow className="hover:bg-transparent">
              <TableHead>Line</TableHead>
              <TableHead className="w-36">Quantity</TableHead>
              <TableHead className={cn('text-right', PRICE_HEAD)}>
                <span className={PRICE_CONTENT}>Price</span>
              </TableHead>
              <TableHead className="w-28 text-right">Amount</TableHead>
              <TableHead className="w-14">
                <span className="sr-only">Options</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map(renderRow)}
            {rows.length === 0 && (
              <TableRow className="hover:bg-transparent">
                <TableCell
                  colSpan={COLUMN_COUNT}
                  className="py-6 text-center text-muted-foreground"
                >
                  No lines: every charge of the plan is excluded.
                </TableCell>
              </TableRow>
            )}
            {excluded.map(component => (
              <TableRow
                key={`excluded-${component.id}`}
                className="text-muted-foreground hover:bg-transparent"
              >
                <TableCell colSpan={COLUMN_COUNT - 2} className="py-2">
                  <span className="flex min-w-0 items-center gap-2">
                    <span className="truncate line-through" title={component.name}>
                      {component.name}
                    </span>
                    <span className="shrink-0 text-xs">Excluded</span>
                  </span>
                </TableCell>
                <TableCell colSpan={2} className="py-2 text-right">
                  {/* Brought back with the row's own action button, as the other rows' actions. */}
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <RowActionButton
                        className={SUBTLE_ROW_ACTION}
                        onClick={() => actions.toggleRemoval(component.id)}
                        aria-label={`Include ${component.name}`}
                      >
                        <Undo2 />
                      </RowActionButton>
                    </TooltipTrigger>
                    <TooltipContent>Include again</TooltipContent>
                  </Tooltip>
                </TableCell>
              </TableRow>
            ))}
            {discounts.map(discount => (
              <TableRow key={discount.key} className="hover:bg-transparent">
                <TableCell colSpan={COLUMN_COUNT - 1} className="py-2.5">
                  <FirstLine className="min-w-0 gap-2">
                    {/* In its tile, as a product's icon: neutral, a step lighter than the row. */}
                    <span
                      aria-hidden
                      className="inline-flex size-6 shrink-0 items-center justify-center rounded-md border border-foreground/12 bg-foreground/[0.06] text-muted-foreground [&_svg]:size-3.5"
                    >
                      {discount.icon}
                    </span>
                    <span className="truncate font-mono font-medium text-foreground">
                      {discount.name}
                    </span>
                    {discount.gives && (
                      <span className="truncate text-muted-foreground">{discount.gives}</span>
                    )}
                    <Badge variant="secondary" size="sm" className="shrink-0 font-normal">
                      Coupon
                    </Badge>
                  </FirstLine>
                </TableCell>
                <TableCell className="py-2.5">
                  <FirstLine className="justify-end">
                    <RowActionButton
                      className={SUBTLE_ROW_ACTION}
                      onClick={discount.onRemove}
                      aria-label={`Remove coupon ${discount.name}`}
                    >
                      <X />
                    </RowActionButton>
                  </FirstLine>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
      {bands}
    </div>
  )
}

// The row's actions behind the app's row action button, as in Settings and on a new subscription.
const LineMenu = ({ label, children }: { label: string; children: ReactNode }) => (
  <DropdownMenu modal={false}>
    <DropdownMenuTrigger asChild>
      <RowActionButton className={SUBTLE_ROW_ACTION} aria-label={`Options for ${label}`}>
        <MoreHorizontal />
      </RowActionButton>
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

const SeatQuantity = ({
  name,
  value,
  invalid,
  onChange,
}: {
  name: string
  value?: number
  invalid: boolean
  onChange: (count: number | undefined) => void
}) => (
  <QuantityField
    value={value}
    onChange={v => onChange(v ? parseInt(v) : undefined)}
    unit={value === 1 ? 'seat' : 'seats'}
    label={`${name} seats`}
    invalid={invalid}
  />
)

const ExampleQuantity = ({
  name,
  quantity,
  onChange,
}: {
  name: string
  quantity: string
  onChange: (value: string) => void
}) => (
  <QuantityField
    value={quantity}
    onChange={onChange}
    unit="est."
    placeholder="—"
    label={`${name}: example quantity shown on the quote`}
  />
)
