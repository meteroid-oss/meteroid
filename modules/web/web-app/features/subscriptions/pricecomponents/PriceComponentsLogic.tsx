import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Input,
  cn,
} from '@md/ui'



import { type ComponentFeeType, feeTypeFromPrice, formDataToPrice } from '@/features/pricing'
import {
  getPrice,
  getPriceBillingLabel,
} from '@/lib/mapping/priceToSubscriptionFee'
import { formatCurrencyNoRounding, formatUsage } from '@/lib/utils/numbers'
import {
  ComponentOverride,
  ComponentParameterization,
  ExtraComponent,
} from '@/pages/tenants/subscription/create/state'
import { PriceComponent as ProtoPriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import { Price } from '@/rpc/api/prices/v1/models_pb'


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

/** The seats a seat charge starts with, under its configuration (the line table has its own). */
const SeatCount = ({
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
