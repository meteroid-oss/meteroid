import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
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
import { MoreHorizontalIcon, Pencil } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { RowActionButton } from '@/components/RowActionButton'
import { QuantityField } from '@/components/table/QuantityField'
import {
  AddMenuButton,
  FrameFooter,
  framedTable,
} from '@/features/customers/cards/ContainedTableSection'
import { useChargeContext } from '@/features/plans/canvas/ChargeRow'
import { billedWords, countsWords, priceWords } from '@/features/plans/canvas/billingWords'
import { type ComponentFeeType, feeTypeFromPrice, formDataToPrice } from '@/features/pricing'
import { useCreditUnits } from '@/features/pricing/CreditUnitPriceFields'
import {
  FeeForm,
  ChargeSheet,
  FeeProductMenu,
  feeFromProduct,
  PlanChargePriceForm,
  salesCadence,
} from '@/features/subscriptions/pricecomponents/ChargeDialogs'
import {
  modelAmountRequest,
  quantityFigures,
  useModelAmounts,
  withModelAmount,
} from '@/features/subscriptions/pricecomponents/chargeFigures'
import { formatSubscriptionFee } from '@/features/subscriptions/utils/fees'
import {
  getPrice,
  getPriceBillingLabel,
  isPaidCreditPack,
  priceToSubscriptionFee,
} from '@/lib/mapping/priceToSubscriptionFee'
import { formatCurrencyNoRounding, formatUsage } from '@/lib/utils/numbers'
import {
  ComponentOverride,
  ComponentParameterization,
  ExtraComponent,
} from '@/pages/tenants/subscription/create/state'
import { PriceComponent as ProtoPriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import { Price } from '@/rpc/api/prices/v1/models_pb'

import type { ChargeContext } from '@/features/plans/canvas/billingWords'
import type { ChargeFigures } from '@/features/subscriptions/pricecomponents/chargeFigures'
import type { ProductWithPrice } from '@/rpc/api/products/v1/models_pb'
import type { ReactNode } from 'react'

// --- State types ---

// Informative usage example for a usage-based component. Matched to the
// persisted quote component by `componentId` (plan price component) when
// available, otherwise by `name` (for extra components). Display-only.
export interface UsageExampleEntry {
  componentId?: string
  name?: string
  quantity: string
}

export interface PriceComponentsState {
  /** The plan option bought (its alias); unset: the default one sold in the currency. */
  option?: string
  components: {
    removed: string[]
    parameterized: ComponentParameterization[]
    overridden: ComponentOverride[]
    extra: ExtraComponent[]
    usageExamples?: UsageExampleEntry[]
  }
}

// --- Helpers ---

export function deriveFeeType(component: ProtoPriceComponent): ComponentFeeType {
  const price = component.prices[0]
  if (!price) return 'rate'
  return feeTypeFromPrice(price)
}

// --- State transitions (shared by every pricing editor) ---

export type UsageExampleKey = { componentId?: string; name?: string }

export function requiresConfiguration(
  component: ProtoPriceComponent,
  state: PriceComponentsState
): boolean {
  const feeType = deriveFeeType(component)
  // A custom seat price still bills a seat count; a custom capacity has its one level.
  if (feeType === 'slot') return true
  if (state.components.overridden.some(o => o.componentId === component.id)) return false
  return feeType === 'capacity' && component.prices.length > 1
}

export function isComponentConfigured(
  component: ProtoPriceComponent,
  state: PriceComponentsState
): boolean {
  if (!requiresConfiguration(component, state)) return true

  const config = state.components.parameterized.find(p => p.componentId === component.id)
  if (!config) return false

  const feeType = deriveFeeType(component)
  if (feeType === 'slot') return config.initialSlotCount !== undefined
  if (feeType === 'capacity' && component.prices.length > 1)
    return config.committedCapacity !== undefined
  return false
}

export function pricingConfigurationErrors(
  planComponents: ProtoPriceComponent[],
  state: PriceComponentsState
): string[] {
  return planComponents
    .filter(
      c =>
        !state.components.removed.includes(c.id) &&
        requiresConfiguration(c, state) &&
        !isComponentConfigured(c, state)
    )
    .map(c => `${c.name} requires configuration`)
}

export const pricingTransitions = {
  toggleRemoval: <S extends PriceComponentsState>(prev: S, componentId: string): S => ({
    ...prev,
    components: {
      ...prev.components,
      removed: prev.components.removed.includes(componentId)
        ? prev.components.removed.filter(id => id !== componentId)
        : [...prev.components.removed, componentId],
      parameterized: prev.components.removed.includes(componentId)
        ? prev.components.parameterized
        : prev.components.parameterized.filter(p => p.componentId !== componentId),
    },
  }),

  updateConfiguration: <S extends PriceComponentsState>(
    prev: S,
    componentId: string,
    config: Partial<ComponentParameterization>
  ): S => {
    const existing = prev.components.parameterized.find(p => p.componentId === componentId)
    return {
      ...prev,
      components: {
        ...prev.components,
        parameterized: existing
          ? prev.components.parameterized.map(p =>
              p.componentId === componentId ? { ...p, ...config } : p
            )
          : [...prev.components.parameterized, { componentId, ...config }],
      },
    }
  },

  // The seat count stays: the server applies it to the custom price. The capacity level chosen
  // was one of the plan's prices, which the custom one replaces.
  addOverride: <S extends PriceComponentsState>(
    prev: S,
    componentId: string,
    override: ComponentOverride
  ): S => ({
    ...prev,
    components: {
      ...prev.components,
      overridden: [
        ...prev.components.overridden.filter(o => o.componentId !== componentId),
        override,
      ],
      parameterized: prev.components.parameterized.flatMap(p =>
        p.componentId !== componentId
          ? [p]
          : p.initialSlotCount === undefined
            ? []
            : [{ componentId, initialSlotCount: p.initialSlotCount }]
      ),
    },
  }),

  removeOverride: <S extends PriceComponentsState>(prev: S, componentId: string): S => ({
    ...prev,
    components: {
      ...prev.components,
      overridden: prev.components.overridden.filter(o => o.componentId !== componentId),
    },
  }),

  // Capacity levels and custom prices were read off the old option's prices; seats still hold.
  changeOption: <S extends PriceComponentsState>(prev: S, option: string): S => ({
    ...prev,
    option,
    components: {
      ...prev.components,
      parameterized: prev.components.parameterized.flatMap(p =>
        p.initialSlotCount === undefined
          ? []
          : [{ componentId: p.componentId, initialSlotCount: p.initialSlotCount }]
      ),
      overridden: [],
    },
  }),

  addExtra: <S extends PriceComponentsState>(prev: S, component: ExtraComponent): S => ({
    ...prev,
    components: { ...prev.components, extra: [...prev.components.extra, component] },
  }),

  removeExtra: <S extends PriceComponentsState>(prev: S, index: number): S => ({
    ...prev,
    components: {
      ...prev.components,
      extra: prev.components.extra.filter((_, i) => i !== index),
    },
  }),

  updateExtra: <S extends PriceComponentsState>(
    prev: S,
    index: number,
    component: ExtraComponent
  ): S => ({
    ...prev,
    components: {
      ...prev.components,
      extra: prev.components.extra.map((c, i) => (i === index ? component : c)),
    },
  }),

  setExampleQuantity: <S extends PriceComponentsState>(
    prev: S,
    key: UsageExampleKey,
    quantity: string
  ): S => {
    const examples = prev.components.usageExamples ?? []
    const matches = (e: UsageExampleEntry) =>
      key.componentId ? e.componentId === key.componentId : e.name === key.name
    const without = examples.filter(e => !matches(e))
    const next =
      quantity.trim() === ''
        ? without
        : [...without, { componentId: key.componentId, name: key.name, quantity }]
    return {
      ...prev,
      components: { ...prev.components, usageExamples: next },
    }
  },
}

export function getExampleQuantity(state: PriceComponentsState, key: UsageExampleKey): string {
  const examples = state.components.usageExamples ?? []
  const match = examples.find(e =>
    key.componentId ? e.componentId === key.componentId : e.name === key.name
  )
  return match?.quantity ?? ''
}

export function getComponentBillingLabel(component: ProtoPriceComponent): string {
  const price = component.prices[0]
  if (price) return getPriceBillingLabel(price)
  return 'Monthly'
}

/** The price a plan component is shown at: its override, its committed capacity, else its own. */
export function planComponentDisplayPrice(
  component: ProtoPriceComponent,
  configuration: ComponentParameterization | undefined,
  override: ComponentOverride | undefined,
  currency: string
): Price | undefined {
  if (override) return formDataToPrice(override.feeType, override.formData, currency)
  const threshold =
    configuration?.committedCapacity !== undefined
      ? component.prices.find(
          p =>
            p.pricing.case === 'capacityPricing' &&
            p.pricing.value.included === configuration.committedCapacity
        )
      : undefined
  return threshold ?? getPrice(component)
}

/** The plan's own price of a component, the capacity level chosen: what a custom price starts from. */
const planPrice = (
  component: ProtoPriceComponent,
  configuration: ComponentParameterization | undefined,
  currency: string
) => planComponentDisplayPrice(component, configuration, undefined, currency)

/** The figures of a line's price, at its seat count. */
const lineFigures = (price: Price | undefined, seats: number | undefined, ctx?: ChargeContext) =>
  price ? quantityFigures(price, { seats, ctx }) : undefined

// --- Main component ---

interface PriceComponentsLogicProps {
  /** The plan's charges as bought in the chosen option (see `inOption`). */
  planComponents: ProtoPriceComponent[]
  currency: string
  state: PriceComponentsState
  onStateChange: (state: PriceComponentsState) => void
  onValidationChange?: (isValid: boolean, errors: string[]) => void
  /** Where a new fee's products and metrics come from. */
  familyLocalId?: string
  showUsageExamples?: boolean
  exampleAmountByKey?: Map<string, string | undefined>
}

type Editing =
  | { what: 'price'; componentId: string }
  | { what: 'fee'; index: number }
  | { what: 'newFee'; product?: ProductWithPrice; name?: string }

export const PriceComponentsLogic = ({
  planComponents,
  currency,
  state,
  onStateChange,
  onValidationChange,
  familyLocalId,
  showUsageExamples = false,
  exampleAmountByKey,
}: PriceComponentsLogicProps) => {
  const [editing, setEditing] = useState<Editing>()
  const [addingFee, setAddingFee] = useState(false)

  const onValidationChangeRef = useRef(onValidationChange)
  onValidationChangeRef.current = onValidationChange

  const setState = (updater: (prev: PriceComponentsState) => PriceComponentsState) => {
    onStateChange(updater(state))
  }

  useEffect(() => {
    const errors = pricingConfigurationErrors(planComponents, state)
    onValidationChangeRef.current?.(errors.length === 0, errors)
  }, [state.components, planComponents])

  const getExampleAmount = (key: UsageExampleKey): string | undefined =>
    exampleAmountByKey?.get(key.componentId ?? key.name ?? '')
  const setExampleQuantity = (key: UsageExampleKey, quantity: string) =>
    setState(prev => pricingTransitions.setExampleQuantity(prev, key, quantity))

  const cadence = salesCadence(planComponents)
  const lines = planComponents.map(component => {
    const configuration = state.components.parameterized.find(p => p.componentId === component.id)
    const override = state.components.overridden.find(o => o.componentId === component.id)
    const price = planComponentDisplayPrice(component, configuration, override, currency)
    const seats = deriveFeeType(component) === 'slot' ? configuration?.initialSlotCount : undefined
    return { component, configuration, override, price, seats }
  })
  const extras = state.components.extra.map(extra => ({
    extra,
    price: formDataToPrice(extra.feeType, extra.formData, currency),
  }))
  // A count priced by a model: its amount is the server's.
  const amounts = useModelAmounts(
    [
      ...lines.flatMap(l =>
        modelAmountRequest(`c:${l.component.id}`, lineFigures(l.price, l.seats))
      ),
      ...extras.flatMap((e, i) => modelAmountRequest(`x:${i}`, lineFigures(e.price, undefined))),
    ],
    currency
  )
  const close = () => setEditing(undefined)
  const editingPrice =
    editing?.what === 'price' ? lines.find(l => l.component.id === editing.componentId) : undefined

  return (
    // The app's contained, compact table, as the quote editor's lines: Line · Quantity · Price ·
    // Amount · actions. A row opened up (a price, a fee) spans the five.
    <div className={framedTable}>
      <Table className="table-fixed">
        <TableHeader>
          <TableRow className="hover:bg-transparent">
            <TableHead>Line</TableHead>
            <TableHead className="w-36">Quantity</TableHead>
            <TableHead className="w-28 text-right">Price</TableHead>
            <TableHead className="w-28 text-right">Amount</TableHead>
            <TableHead className="w-20">
              <span className="sr-only">Actions</span>
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {lines.map(({ component, configuration, override, price, seats }) => {
            const excluded = state.components.removed.includes(component.id)
            return (
              <PlanChargeLine
                key={component.id}
                component={component}
                price={price}
                configuration={configuration}
                override={override}
                seats={seats}
                amounts={amounts}
                currency={currency}
                excluded={excluded}
                needsConfiguration={
                  !excluded &&
                  requiresConfiguration(component, state) &&
                  !isComponentConfigured(component, state)
                }
                onOverride={() => setEditing({ what: 'price', componentId: component.id })}
                onResetOverride={() =>
                  setState(prev => pricingTransitions.removeOverride(prev, component.id))
                }
                onToggleExclude={() =>
                  setState(prev => pricingTransitions.toggleRemoval(prev, component.id))
                }
                onConfigure={config =>
                  setState(prev =>
                    pricingTransitions.updateConfiguration(prev, component.id, config)
                  )
                }
                example={
                  showUsageExamples
                    ? {
                        quantity: getExampleQuantity(state, { componentId: component.id }),
                        amount: getExampleAmount({ componentId: component.id }),
                        onChange: v => setExampleQuantity({ componentId: component.id }, v),
                      }
                    : undefined
                }
              />
            )
          })}

          {extras.map(({ extra, price }, index) => (
            <ExtraChargeLine
              key={`extra-${index}`}
              extra={extra}
              price={price}
              figures={withModelAmount(lineFigures(price, undefined), amounts, `x:${index}`)}
              currency={currency}
              onEdit={() => setEditing({ what: 'fee', index })}
              onRemove={() => setState(prev => pricingTransitions.removeExtra(prev, index))}
              example={
                showUsageExamples
                  ? {
                      quantity: getExampleQuantity(state, { name: extra.name }),
                      amount: getExampleAmount({ name: extra.name }),
                      onChange: v => setExampleQuantity({ name: extra.name }, v),
                    }
                  : undefined
              }
            />
          ))}

          {!planComponents.length && !state.components.extra.length && (
            <TableRow className="hover:bg-transparent">
              <TableCell colSpan={COLUMNS} className="py-6 text-center text-muted-foreground">
                No charges on this plan.
              </TableCell>
            </TableRow>
          )}
        </TableBody>
      </Table>

      {/* Under the rows, inside the frame: your products first, a new charge under them. A product
          goes straight in as it stands; a new charge opens in the slide-out. */}
      <FrameFooter>
        <AddMenuButton label="Add a fee" open={addingFee} onOpenChange={setAddingFee}>
          <FeeProductMenu
            currency={currency}
            familyLocalId={familyLocalId}
            onPick={product => {
              setAddingFee(false)
              const fee = feeFromProduct(product, cadence)
              if (fee) setState(prev => pricingTransitions.addExtra(prev, fee))
              else setEditing({ what: 'newFee', product })
            }}
            onNew={name => {
              setAddingFee(false)
              setEditing({ what: 'newFee', name })
            }}
          />
        </AddMenuButton>
      </FrameFooter>

      {/* A price or a fee opens in the slide-out, as the plan editor's Add a charge: the table stays put. */}
      {editingPrice && (
        <ChargeSheet
          title={editingPrice.override ? 'Edit the custom price' : 'Set a custom price'}
          description={`What ${editingPrice.component.name} costs on this subscription, in place of the plan's price.`}
          onClose={close}
        >
          <PlanChargePriceForm
            component={editingPrice.component}
            price={planPrice(editingPrice.component, editingPrice.configuration, currency)}
            override={editingPrice.override}
            currency={currency}
            onClose={close}
            onSave={next => {
              setState(prev =>
                pricingTransitions.addOverride(prev, editingPrice.component.id, next)
              )
              close()
            }}
          />
        </ChargeSheet>
      )}
      {editing?.what === 'fee' && state.components.extra[editing.index] && (
        <ChargeSheet
          title="Edit the fee"
          description="A fee on top of the plan, billed with this subscription."
          onClose={close}
        >
          <FeeForm
            fee={state.components.extra[editing.index]}
            currency={currency}
            cadence={cadence}
            familyLocalId={familyLocalId}
            onClose={close}
            onSave={fee => {
              const index = editing.index
              setState(prev => pricingTransitions.updateExtra(prev, index, fee))
              close()
            }}
          />
        </ChargeSheet>
      )}
      {editing?.what === 'newFee' && (
        <ChargeSheet
          title="Add a fee"
          description="A charge on top of the plan, billed with this subscription."
          onClose={close}
        >
          <FeeForm
            currency={currency}
            cadence={cadence}
            familyLocalId={familyLocalId}
            startProduct={editing.product}
            startName={editing.name}
            onClose={close}
            onSave={fee => {
              setState(prev => pricingTransitions.addExtra(prev, fee))
              close()
            }}
          />
        </ChargeSheet>
      )}
    </div>
  )
}

// --- Lines: a charge's name and what it is, its figures, its actions ---

interface Example {
  quantity: string
  amount?: string
  onChange: (value: string) => void
}

/** "Per seat · billed monthly, upfront": what a price is and when it bills, in plan words. */
const describe = (price: Price | undefined, ctx: ChargeContext) =>
  price
    ? [countsWords(price, ctx), billedWords(price, ctx)].filter(Boolean).join(' · ')
    : 'Included without a price'

// Line · Quantity · Price · Amount · actions.
const COLUMNS = 5

const NONE = <span className="text-muted-foreground">—</span>

// Every cell's first line is this tall, so text and inputs share a baseline across the row.
const FirstLine = ({ className, children }: { className?: string; children: ReactNode }) => (
  <div className={cn('flex min-h-7 items-center', className)}>{children}</div>
)

/** A charge's quantity, unit price and amount, each in its column. */
const figureCells = (figures: ChargeFigures | undefined, fallback?: ReactNode) => ({
  quantity:
    figures?.quantity !== undefined ? (
      <span className="tabular-nums">{formatUsage(figures.quantity)}</span>
    ) : (
      NONE
    ),
  price: figures ? (
    <span
      className={cn(
        figures.inWords
          ? 'text-right text-xs text-muted-foreground'
          : 'whitespace-nowrap tabular-nums'
      )}
    >
      {figures.unitPrice}
    </span>
  ) : (
    (fallback ?? NONE)
  ),
  amount: figures?.amount ? (
    <span className="font-medium text-foreground">{figures.amount}</span>
  ) : (
    NONE
  ),
})

/** The name on one line, what it is on the next; its quantity, price, amount and actions. */
const ChargeRow = ({
  name,
  description,
  badge,
  muted,
  warn,
  quantity,
  price,
  amount,
  actions,
}: {
  name: string
  description: string
  badge?: string
  /** Excluded: struck through, its figures left out. */
  muted?: boolean
  /** Missing what it needs to be billed, e.g. its seats. */
  warn?: boolean
  quantity: ReactNode
  price: ReactNode
  amount: ReactNode
  actions: ReactNode
}) => (
  <TableRow className={cn('group', warn && 'bg-warning/5', muted && 'text-muted-foreground')}>
    <TableCell className="py-2 align-top">
      <FirstLine className="min-w-0 gap-2">
        <span
          className={cn('truncate font-medium', muted ? 'line-through' : 'text-foreground')}
          title={name}
        >
          {name}
        </span>
        {badge && !muted && (
          <Badge variant="secondary" size="sm" className="shrink-0 font-normal">
            {badge}
          </Badge>
        )}
      </FirstLine>
      {!muted && (
        <p className="truncate text-xs text-muted-foreground" title={description}>
          {description}
        </p>
      )}
    </TableCell>
    <TableCell className="py-2 align-top">
      <FirstLine>{!muted && quantity}</FirstLine>
    </TableCell>
    <TableCell className="py-2 text-right align-top">
      <FirstLine className="justify-end">{!muted && price}</FirstLine>
    </TableCell>
    <TableCell className="py-2 text-right align-top">
      <FirstLine className="justify-end whitespace-nowrap tabular-nums">
        {!muted && amount}
      </FirstLine>
    </TableCell>
    <TableCell className="py-2 align-top">
      <FirstLine className="justify-end gap-1">{actions}</FirstLine>
    </TableCell>
  </TableRow>
)

/** A usage charge's example quantity, as the quote editor's: "est." and the count. */
const EstimateQuantity = ({ name, quantity, onChange }: Example & { name: string }) => (
  <QuantityField
    value={quantity}
    onChange={onChange}
    unit="est."
    placeholder="—"
    label={`${name}: example quantity`}
  />
)

const estimateAmount = (example: Example, currency: string) =>
  example.quantity.trim() !== '' && example.amount ? (
    <span className="text-muted-foreground">
      ≈ {formatCurrencyNoRounding(example.amount, currency)}
    </span>
  ) : (
    NONE
  )

/** Usage, a capacity or a credit pack: their price in words. */
const SummaryFigures = ({
  price,
  ctx,
  currency,
}: {
  price: Price
  ctx: ChargeContext
  currency: string
}) => {
  const creditUnits = useCreditUnits()
  if (price.pricing.case === 'creditPricing') {
    const granted = formatSubscriptionFee(
      priceToSubscriptionFee(price, { creditUnits }),
      currency,
      creditUnits
    ).details
    const { unitPrice, quantity } = price.pricing.value
    return (
      <div>
        <span className="font-medium tabular-nums text-foreground">
          {isPaidCreditPack(price)
            ? formatCurrencyNoRounding(Number(unitPrice || 0) * Math.max(quantity, 1), currency)
            : 'Included'}
        </span>
        {granted && <div className="text-xs text-muted-foreground">{granted}</div>}
      </div>
    )
  }
  return <span className="text-xs text-muted-foreground">{priceWords(price, ctx)}</span>
}

const lineMenuButton = (label: string) => (
  <DropdownMenuTrigger asChild>
    <RowActionButton aria-label={`${label} actions`}>
      <MoreHorizontalIcon />
    </RowActionButton>
  </DropdownMenuTrigger>
)

/** A row's pencil: what it edits in its tooltip. */
const EditAction = ({ label, onClick }: { label: string; onClick: () => void }) => (
  <Tooltip>
    <TooltipTrigger asChild>
      <RowActionButton aria-label={label} onClick={onClick}>
        <Pencil />
      </RowActionButton>
    </TooltipTrigger>
    <TooltipContent>{label}</TooltipContent>
  </Tooltip>
)

const PlanChargeLine = ({
  component,
  price,
  configuration,
  override,
  seats,
  amounts,
  currency,
  excluded,
  needsConfiguration,
  onOverride,
  onResetOverride,
  onToggleExclude,
  onConfigure,
  example,
}: {
  component: ProtoPriceComponent
  price?: Price
  configuration?: ComponentParameterization
  override?: ComponentOverride
  seats?: number
  amounts: Map<string, string | undefined>
  currency: string
  excluded: boolean
  needsConfiguration: boolean
  onOverride: () => void
  onResetOverride: () => void
  onToggleExclude: () => void
  onConfigure: (config: Partial<ComponentParameterization>) => void
  example?: Example
}) => {
  const ctx = useChargeContext(component)
  const feeType = deriveFeeType(component)
  const name = override?.name || component.name
  const figures = withModelAmount(lineFigures(price, seats, ctx), amounts, `c:${component.id}`)
  const levels = !override && feeType === 'capacity' && component.prices.length > 1

  const actions = excluded ? (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      className="h-7 px-2 text-xs"
      onClick={onToggleExclude}
    >
      Include
    </Button>
  ) : (
    <>
      <EditAction
        label={override ? 'Edit the custom price' : 'Set a custom price'}
        onClick={onOverride}
      />
      <DropdownMenu modal={false}>
        {lineMenuButton(name)}
        <DropdownMenuContent align="end">
          {override && (
            <>
              <DropdownMenuItem onSelect={onResetOverride}>Reset to plan price</DropdownMenuItem>
              <DropdownMenuSeparator />
            </>
          )}
          <DropdownMenuItem onSelect={onToggleExclude} className="text-destructive">
            Exclude from this subscription
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </>
  )

  const fallback = price && <SummaryFigures price={price} ctx={ctx} currency={currency} />
  const cells = figureCells(figures, fallback)
  const usage = !excluded && example && isExampleUsage(price) ? example : undefined

  // What sets the amount sits in Quantity: the seats it starts with, the level bought, or an
  // example count for usage.
  const quantity =
    feeType === 'slot' ? (
      <SeatCount
        name={name}
        value={configuration?.initialSlotCount}
        invalid={needsConfiguration}
        onChange={count => onConfigure({ initialSlotCount: count })}
        inline
      />
    ) : levels ? (
      <div className="w-full">
        <ComponentConfigurationFields
          component={component}
          configuration={configuration}
          currency={currency}
          onUpdateConfiguration={onConfigure}
        />
      </div>
    ) : usage ? (
      <EstimateQuantity name={name} {...usage} />
    ) : (
      cells.quantity
    )

  return (
    <ChargeRow
      name={name}
      description={describe(price, ctx)}
      badge={override ? 'Custom price' : undefined}
      muted={excluded}
      warn={needsConfiguration}
      quantity={quantity}
      price={cells.price}
      amount={usage ? estimateAmount(usage, currency) : cells.amount}
      actions={actions}
    />
  )
}

const ExtraChargeLine = ({
  extra,
  price,
  figures,
  currency,
  onEdit,
  onRemove,
  example,
}: {
  extra: ExtraComponent
  price: Price
  figures?: ChargeFigures
  currency: string
  onEdit: () => void
  onRemove: () => void
  example?: Example
}) => {
  const ctx: ChargeContext = {}
  const cells = figureCells(figures, <SummaryFigures price={price} ctx={ctx} currency={currency} />)
  const usage = example && isExampleUsage(price) ? example : undefined
  return (
    <ChargeRow
      name={extra.name}
      description={describe(price, ctx)}
      badge="Added"
      quantity={usage ? <EstimateQuantity name={extra.name} {...usage} /> : cells.quantity}
      price={cells.price}
      amount={usage ? estimateAmount(usage, currency) : cells.amount}
      actions={
        <>
          <EditAction label="Edit the fee" onClick={onEdit} />
          <DropdownMenu modal={false}>
            {lineMenuButton(extra.name)}
            <DropdownMenuContent align="end">
              <DropdownMenuItem onSelect={onRemove} className="text-destructive">
                Remove fee
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </>
      }
    />
  )
}

// Usage priced by dimension has no one quantity to show an example at.
const isExampleUsage = (price: Price | undefined) =>
  price?.pricing.case === 'usagePricing' &&
  price.pricing.value.model.case !== 'dimensionRates' &&
  price.pricing.value.model.case !== 'rateCard'

/** The seats a seat charge starts with: its price, custom or not, bills them. */
const SeatCount = ({
  name,
  value,
  invalid,
  onChange,
  inline = false,
}: {
  name: string
  value?: number
  invalid: boolean
  onChange: (count: number | undefined) => void
  /** In a charge's row, beside its amount: no lead-in. */
  inline?: boolean
}) =>
  inline ? (
    // In a charge's row: the table's quantity field, in the same place as an estimate's.
    <QuantityField
      value={value}
      onChange={v => onChange(v ? parseInt(v) : undefined)}
      unit={value === 1 ? 'seat' : 'seats'}
      label={`${name} seats`}
      invalid={invalid}
    />
  ) : (
    <label className="mt-2 flex items-center gap-2 text-xs text-muted-foreground">
      Starts with
      <Input
        type="number"
        min="0"
        value={value ?? ''}
        onChange={e => onChange(e.target.value ? parseInt(e.target.value) : undefined)}
        aria-label={`${name} seats`}
        aria-invalid={invalid}
        className={cn('h-7 w-20 px-2 text-sm', invalid && 'border-warning')}
      />
      {value === 1 ? 'seat' : 'seats'}
    </label>
  )

export const ComponentConfigurationFields = ({
  component,
  configuration,
  currency,
  onUpdateConfiguration,
}: {
  component: ProtoPriceComponent
  configuration?: ComponentParameterization
  currency: string
  onUpdateConfiguration: (config: Partial<ComponentParameterization>) => void
}) => {
  const feeType = deriveFeeType(component)

  if (feeType === 'slot') {
    return (
      <SeatCount
        name={component.name}
        value={configuration?.initialSlotCount}
        invalid={configuration?.initialSlotCount === undefined}
        onChange={count => onUpdateConfiguration({ initialSlotCount: count })}
      />
    )
  }

  if (feeType === 'capacity' && component.prices.length > 1) {
    return (
      <Select
        value={configuration?.committedCapacity?.toString() || ''}
        onValueChange={value => onUpdateConfiguration({ committedCapacity: BigInt(value) })}
      >
        <SelectTrigger className="h-8 text-xs" aria-label={`${component.name} level`}>
          <SelectValue placeholder="Choose the included amount" />
        </SelectTrigger>
        <SelectContent>
          {component.prices
            .filter(p => p.pricing.case === 'capacityPricing')
            .map(p => {
              const cap = p.pricing.value as { included: bigint; rate: string }
              return (
                <SelectItem key={cap.included.toString()} value={cap.included.toString()}>
                  <div className="flex w-full items-center justify-between">
                    <span>{formatUsage(Number(cap.included))} included</span>
                    <span className="ml-2 text-muted-foreground">
                      {formatCurrencyNoRounding(cap.rate, currency)}
                    </span>
                  </div>
                </SelectItem>
              )
            })}
        </SelectContent>
      </Select>
    )
  }

  return null
}

/** An example quantity of usage, priced by the server, shown on the quote. */
