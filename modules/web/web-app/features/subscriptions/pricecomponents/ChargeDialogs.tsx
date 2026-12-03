import { skipToken } from '@connectrpc/connect-query'
import {
  Command,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
} from '@md/ui'
import { PlusIcon } from 'lucide-react'
import { useMemo, useState, type ReactNode } from 'react'

import { productCharge, useChargeLock } from '@/features/plans/charges/ChargeForm'
import { compileCharge, decompileCharge } from '@/features/plans/charges/compile'
import { hasTerm, termFormValue } from '@/features/plans/currencies/priceCells'
import { useComponentMetric } from '@/features/plans/pricecomponents/componentRefs'
import { feeTypeToHuman } from '@/features/plans/pricecomponents/utils'
import { ConfigurePricePanel } from '@/features/pricing/configure/ConfigurePricePanel'
import {
  chargeOfPrice,
  lineKindLabel,
  productPriceChoices,
} from '@/features/pricing/configure/priceChoices'
import { feeTypeFromPrice } from '@/features/pricing/conversions'
import { extractStructuralInfo, protoFeeTypeToComponentFeeType } from '@/features/pricing/formData'
import { ProductIcon } from '@/features/productCatalog/items/ProductIcon'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useQuery } from '@/lib/connectrpc'
import {
  getPlanOverview,
  getPlanWithVersionByVersionId,
} from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { listPricesByProduct } from '@/rpc/api/prices/v1/prices-PricesService_connectquery'
import { listProductsWithPrices } from '@/rpc/api/products/v1/products-ProductsService_connectquery'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

import type { StoredCharge } from '@/features/plans/charges/ChargeForm'
import type { ChargeBodyContext } from '@/features/plans/charges/InlineChargeFields'
import type { ChargeLock } from '@/features/plans/charges/compile'
import type { PanelResult } from '@/features/pricing/configure/ConfigurePricePanel'
import type { ComponentFeeType } from '@/features/pricing/conversions'
import type { ComponentOverride } from '@/pages/tenants/subscription/create/state'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { Price } from '@/rpc/api/prices/v1/models_pb'
import type { ProductWithPrice } from '@/rpc/api/products/v1/models_pb'

// What a subscription, a quote, a phase or an amendment prices on its own, in the "Configure
// price" panel: a custom price for one of its charges, a fee on top of the plan.

/** A fee added on top of the plan: the extra component of a subscription, quote or amendment. */
export interface FeeDraft extends StoredCharge {
  name: string
  /** The product reused; none: one is made by name (buildNewProductRef). The fee owns its shape. */
  productId?: string
  /** An existing price of `productId`, billed as it is (`formData` holds its values). */
  priceId?: string
}

/** The product family of a plan version: where a new fee's products and metrics come from. */
export const usePlanVersionFamily = (planVersionId: string | undefined) => {
  const plan = useQuery(
    getPlanWithVersionByVersionId,
    planVersionId ? { localId: planVersionId } : skipToken
  ).data?.plan?.plan
  return useQuery(getPlanOverview, plan?.localId ? { localId: plan.localId } : skipToken).data
    ?.planOverview?.productFamilyLocalId
}

/** The cadence a new fee starts on: the plan's charges' own, else monthly. */
export const salesCadence = (components: PriceComponent[]): BillingPeriod =>
  components.flatMap(c => c.prices).find(hasTerm)?.cadence ?? BillingPeriod.MONTHLY

/** The price a panel's result keeps, as stored charges are: none when it is unchanged. */
const resultCharge = (result: PanelResult, list?: StoredCharge): StoredCharge | undefined => {
  switch (result.price.kind) {
    case 'new':
    case 'existing':
      return result.price.charge
    case 'list':
      return list
    default:
      return undefined
  }
}

/**
 * A product picked from the add menu, as a fee as it stands: its own price in the currency, on the
 * subscription's cadence, as the charge form would save it untouched. None when it can't bill as
 * it is (no price in the currency, a usage product without its metric): it opens in the form.
 */
export const feeFromProduct = (
  item: ProductWithPrice,
  cadence: BillingPeriod
): FeeDraft | undefined => {
  const reused = productCharge(item)
  if (!reused || !item.product || !item.latestPrice) return undefined
  const { feeType, formData } = reused.initial
  if (feeType === 'usage' && !formData.metricId) return undefined
  const start = decompileCharge(feeType, { ...formData, term: termFormValue(cadence) })
  const compiled = compileCharge(start.shape, start.values)
  return {
    name: item.product.name,
    productId: item.product.id,
    feeType: compiled.feeType,
    formData: compiled.formData,
  }
}

// --- A charge's own price, its kind kept ---

interface CustomPriceProps {
  name: string
  currency: string
  cadence: BillingPeriod
  lock: ChargeLock
  product: ChargeBodyContext
  initial: StoredCharge
  /** Its product: its other prices are offered, copied into a new price. */
  productId?: string
  subject?: 'subscription' | 'phase'
  onClose: () => void
  onSave: (charge: StoredCharge) => void
}

/** A live or a phase's charge priced again: its price as it bills, the product's others beside. */
export const CustomPricePanel = ({
  name,
  currency,
  cadence,
  lock,
  product,
  initial,
  productId,
  subject = 'subscription',
  onClose,
  onSave,
}: CustomPriceProps) => (
  <ConfigurePricePanel
    name={name}
    context={lineKindLabel(lock.feeType)}
    subject={subject}
    currency={currency}
    cadence={cadence}
    planCadence={cadence}
    feeType={lock.feeType}
    lock={lock}
    structural={{ metricId: product.metricId, slotUnitName: product.slotUnitName }}
    product={product}
    productId={productId}
    current={{ charge: initial, label: 'Its price now', custom: false }}
    onApply={result => {
      const charge = resultCharge(result)
      if (charge) onSave(charge)
      onClose()
    }}
    onClose={onClose}
  />
)

// --- "Override price" of a plan charge ---

interface PlanChargePriceProps {
  /** The charge as bought: its prices are the option's, in the currency. */
  component: PriceComponent
  /** The plan's price shown for it (the capacity level chosen). */
  price?: Price
  /** Its custom price so far: the form opens on it. */
  override?: ComponentOverride
  currency: string
  subject?: 'subscription' | 'phase'
  onClose: () => void
  onSave: (override: ComponentOverride) => void
}

/** A plan charge's custom price: the plan's price and the product's others beside the form. */
export const PlanChargePricePanel = ({
  component,
  price,
  override,
  currency,
  subject = 'phase',
  onClose,
  onSave,
}: PlanChargePriceProps) => {
  const { feeType, structural, lock } = useChargeLock(component)
  const metric = useComponentMetric(structural.metricId)
  const name = override?.name || component.name
  const plan = price && chargeOfPrice(price, feeType, structural)
  const cadence = price && hasTerm(price) ? price.cadence : BillingPeriod.MONTHLY
  return (
    <ConfigurePricePanel
      name={name}
      context={`${lineKindLabel(feeType)} · The plan's`}
      subject={subject}
      currency={currency}
      cadence={cadence}
      planCadence={cadence}
      feeType={feeType}
      lock={lock ?? { feeType }}
      structural={structural}
      product={{ metric, metricId: structural.metricId, slotUnitName: structural.slotUnitName }}
      productId={component.productId}
      current={
        override
          ? {
              charge: { feeType: override.feeType, formData: override.formData },
              label: 'Custom price',
              custom: true,
            }
          : plan && { charge: plan, label: "The plan's price", custom: false }
      }
      list={price && { price, label: "The plan's price" }}
      renamable
      onApply={result => {
        const charge = resultCharge(result, plan)
        if (charge)
          onSave({
            componentId: component.id,
            name: result.name,
            productId: component.productId,
            ...charge,
          })
        onClose()
      }}
      onClose={onClose}
    />
  )
}

// --- A fee on top of the plan ---

interface FeeProps<F extends FeeDraft> {
  /** The fee edited; none: a new one. */
  fee?: F
  /** The edited fee's name may change; a quote keys its lines by it, so keeps it. */
  renamable?: boolean
  currency: string
  cadence: BillingPeriod
  familyLocalId?: string
  /** A new fee for this product, picked from the products menu (FeeProductMenu). */
  startProduct?: ProductWithPrice
  /** A new charge's name, as typed in the products menu before choosing to create one. */
  startName?: string
  subject?: 'subscription' | 'quote' | 'phase'
  onClose: () => void
  onSave: (fee: FeeDraft | F) => void
}

/**
 * "Add a fee" and "Edit fee": a product of the family, at one of its prices or a new one, or a
 * new charge by name. With `fee`, that fee's name and price.
 */
export const FeePanel = <F extends FeeDraft>(props: FeeProps<F>) =>
  props.fee ? (
    <EditFeePanel {...props} fee={props.fee} />
  ) : props.startProduct?.product ? (
    <ProductFeePanel {...props} item={props.startProduct} />
  ) : (
    <NewChargePanel {...props} />
  )

const EditFeePanel = <F extends FeeDraft>({
  fee,
  renamable = true,
  currency,
  cadence,
  familyLocalId,
  subject = 'subscription',
  onClose,
  onSave,
}: FeeProps<F> & { fee: F }) => {
  const metricId = fee.formData.metricId as string | undefined
  const metric = useComponentMetric(metricId)
  const slotUnitName = fee.formData.slotUnitName as string | undefined
  return (
    <ConfigurePricePanel
      name={fee.name}
      context={`${lineKindLabel(fee.feeType)} · Added`}
      subject={subject}
      currency={currency}
      cadence={cadence}
      planCadence={cadence}
      feeType={fee.feeType}
      // A fee of a product of the catalog keeps its kind; one made by name may become another.
      lock={fee.productId ? { feeType: fee.feeType } : undefined}
      structural={{ metricId, slotUnitName }}
      product={{ metric, metricId, slotUnitName }}
      productId={fee.productId}
      familyLocalId={familyLocalId}
      current={{
        charge: {
          feeType: fee.feeType,
          formData: { term: termFormValue(cadence), ...fee.formData },
        },
        label: fee.priceId ? 'Catalog price' : 'Its price',
        custom: false,
      }}
      renamable={renamable}
      onApply={result => {
        const price = result.price
        if (price.kind === 'unchanged') {
          if (result.name !== fee.name) onSave({ ...fee, name: result.name })
        } else if (price.kind === 'existing') {
          onSave({ ...fee, name: result.name, ...price.charge, priceId: price.price.id })
        } else if (price.kind === 'new') {
          onSave({ ...fee, name: result.name, ...price.charge, priceId: undefined })
        }
        onClose()
      }}
      onClose={onClose}
    />
  )
}

/** The product's price in the currency on the deal's cadence, else its latest there. */
const startingPrice = (
  prices: Price[],
  feeType: ComponentFeeType,
  currency: string,
  cadence: BillingPeriod
) => {
  const { usable } = productPriceChoices(prices, currency, feeType)
  return usable.find(p => !hasTerm(p) || p.cadence === cadence) ?? usable[0]
}

/** A product of the catalog picked to add: its prices beside the form, one picked as it is. */
const ProductFeePanel = ({
  item,
  currency,
  cadence,
  familyLocalId,
  subject = 'subscription',
  onClose,
  onSave,
}: FeeProps<FeeDraft> & { item: ProductWithPrice }) => {
  const product = item.product!
  const reused = useMemo(() => productCharge(item), [item])
  const prices = useQuery(listPricesByProduct, { productId: product.id })
  if (prices.isLoading) return null
  const feeType = reused?.initial.feeType ?? 'rate'
  const start = startingPrice(prices.data?.prices ?? [], feeType, currency, cadence)
  const structural = extractStructuralInfo(feeType, product.feeStructure)
  // No price to bill as it is: a new one, from the product's way of charging.
  const fresh =
    reused &&
    ({
      feeType,
      formData: { ...reused.initial.formData, term: termFormValue(cadence) },
    } as StoredCharge)
  return (
    <ConfigurePricePanel
      name={product.name}
      context={`${lineKindLabel(feeType)} · Catalog`}
      subject={subject}
      currency={currency}
      cadence={cadence}
      planCadence={cadence}
      feeType={feeType}
      structural={structural}
      product={{ metricId: structural.metricId, slotUnitName: structural.slotUnitName }}
      productId={product.id}
      familyLocalId={familyLocalId}
      initial={start?.id}
      current={start ? undefined : fresh && { charge: fresh, label: 'A new price', custom: false }}
      adding="Add product"
      onApply={result => {
        const price = result.price
        if (price.kind === 'existing')
          onSave({
            name: result.name,
            productId: product.id,
            ...price.charge,
            priceId: price.price.id,
          })
        else if (price.kind === 'new')
          onSave({ name: result.name, productId: product.id, ...price.charge })
        onClose()
      }}
      onClose={onClose}
    />
  )
}

/** A new charge by name: its kind picked, then priced. */
const NewChargePanel = ({
  currency,
  cadence,
  familyLocalId,
  startName,
  subject = 'subscription',
  onClose,
  onSave,
}: FeeProps<FeeDraft>) => {
  const [name] = useState(startName ?? '')
  return (
    <ConfigurePricePanel
      name={name}
      context="A new charge"
      subject={subject}
      currency={currency}
      cadence={cadence}
      planCadence={cadence}
      feeType="rate"
      familyLocalId={familyLocalId}
      renamable
      adding="Add charge"
      onApply={result => {
        if (result.price.kind === 'new' && result.name.trim())
          onSave({ name: result.name.trim(), ...result.price.charge })
        onClose()
      }}
      onClose={onClose}
    />
  )
}

/** A product's fee type, else its latest price's (a product made before it kept one). */
const feeTypeOfItem = (item: ProductWithPrice) =>
  item.product?.feeType !== undefined
    ? protoFeeTypeToComponentFeeType(item.product.feeType)
    : item.latestPrice
      ? feeTypeFromPrice(item.latestPrice)
      : undefined

/**
 * The family's products to bill as a fee, searchable, as the app's other add menus (a Command in
 * a Popover); under them, a new charge as the second choice, named after the search.
 */
export const FeeProductMenu = ({
  currency,
  familyLocalId,
  onPick,
  onNew,
  leading,
  placeholder = 'Search products…',
}: {
  currency: string
  familyLocalId?: string
  onPick: (product: ProductWithPrice) => void
  onNew: (name?: string) => void
  /** Groups above the products, filtered by the same search (e.g. the plan's add-ons). */
  leading?: (search: string) => ReactNode
  placeholder?: string
}) => {
  const [search, setSearch] = useState('')
  const query = useDebounceValue(search.trim(), 250)
  const products = useQuery(listProductsWithPrices, {
    currency,
    query: query || undefined,
    familyLocalId,
    pagination: { perPage: 20, page: 0 },
  })
  const items = (products.data?.products ?? []).filter(item => item.product)
  const typed = search.trim()

  return (
    <Command shouldFilter={false}>
      <CommandInput value={search} onValueChange={setSearch} placeholder={placeholder} />
      <CommandList>
        {leading?.(typed)}
        {items.length > 0 ? (
          <CommandGroup heading="Your products">
            {items.map(item => (
              <CommandItem
                key={item.product!.id}
                value={item.product!.id}
                onSelect={() => onPick(item)}
              >
                <ProductIcon icon={item.product!.icon} color={item.product!.color} size="sm" />
                <span className="min-w-0 flex-1 truncate">{item.product!.name}</span>
                {feeTypeOfItem(item) && (
                  <span className="shrink-0 text-xs text-muted-foreground">
                    {feeTypeToHuman(feeTypeOfItem(item)!)}
                  </span>
                )}
              </CommandItem>
            ))}
          </CommandGroup>
        ) : (
          !products.isLoading && (
            <p className="px-3 py-4 text-center text-xs text-muted-foreground">
              {typed ? `No product matches “${typed}”.` : 'No products in this family yet.'}
            </p>
          )
        )}
        <CommandSeparator />
        <CommandGroup>
          <CommandItem value="__new__" onSelect={() => onNew(typed || undefined)}>
            <PlusIcon />
            <span className="truncate">
              {typed ? `Create “${typed}” as a new charge` : 'Create a new charge'}
            </span>
          </CommandItem>
        </CommandGroup>
      </CommandList>
    </Command>
  )
}
