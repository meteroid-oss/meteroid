import { skipToken } from '@connectrpc/connect-query'
import {
  Command,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  Input,
  Label,
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from '@md/ui'
import { PlusIcon } from 'lucide-react'
import { useState, type ReactNode } from 'react'

import { FIELD_HINT, FIELD_LABEL } from '@/components/form/fieldStyles'
import {
  ChargeForm,
  NewChargeForm,
  productCharge,
  useChargeLock,
} from '@/features/plans/charges/ChargeForm'
import {
  ChargeNameInput,
  ChargeSlotsContext,
  ContextChip,
  useChargeSlots,
} from '@/features/plans/charges/InlineChargeFields'
import { compileCharge, decompileCharge } from '@/features/plans/charges/compile'
import { hasTerm, termFormValue } from '@/features/plans/currencies/priceCells'
import { useComponentMetric } from '@/features/plans/pricecomponents/componentRefs'
import { feeTypeToHuman } from '@/features/plans/pricecomponents/utils'
import { feeTypeFromPrice } from '@/features/pricing/conversions'
import { protoFeeTypeToComponentFeeType, buildDefaults } from '@/features/pricing/formData'
import { ProductIcon } from '@/features/productCatalog/items/ProductIcon'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useQuery } from '@/lib/connectrpc'
import {
  getPlanOverview,
  getPlanWithVersionByVersionId,
} from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { listProductsWithPrices } from '@/rpc/api/products/v1/products-ProductsService_connectquery'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

import type { ChargeFormResult, StoredCharge } from '@/features/plans/charges/ChargeForm'
import type { ChargeBodyContext } from '@/features/plans/charges/InlineChargeFields'
import type { ChargeLock } from '@/features/plans/charges/compile'
import type { ComponentOverride } from '@/pages/tenants/subscription/create/state'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { Price } from '@/rpc/api/prices/v1/models_pb'
import type { ProductWithPrice } from '@/rpc/api/products/v1/models_pb'

// The plan editor's charge form for what a subscription, a quote or an amendment prices on its
// own: a custom price for one of its charges, a fee on top of the plan. Each form renders in
// place (a list row opened up) or in a dialog.

/** A fee added on top of the plan: the extra component of a subscription, quote or amendment. */
export interface FeeDraft extends StoredCharge {
  name: string
  /** The product reused; none: one is made by name (buildNewProductRef). The fee owns its shape. */
  productId?: string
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

const priced = (result: ChargeFormResult): StoredCharge | undefined =>
  result.included ? undefined : { feeType: result.feeType, formData: result.formData }

/** The name a custom price is for, fixed, and what it is priced in. */
const FixedName = ({ name, chip }: { name: string; chip: string }) => (
  <div className="flex items-end gap-3">
    <span className="min-w-0 flex-1 truncate pb-1 text-base font-semibold text-foreground">
      {name}
    </span>
    <ContextChip>{chip}</ContextChip>
  </div>
)

/** A form of this file in place, as the plan editor opens a charge in its list. */
export const InlinePanel = ({ children }: { children: ReactNode }) => (
  <div className="space-y-4 bg-muted/30 px-4 py-4">{children}</div>
)

/**
 * A form of this file in a slide-out from the right, as the feature panel: the title over the
 * fields, the invoice preview in the side bar, Cancel and Save in the footer.
 */
export const ChargeSheet = ({
  title,
  description,
  onClose,
  children,
}: {
  title: string
  description: string
  onClose: () => void
  children: ReactNode
}) => {
  const [aside, setAside] = useState<HTMLElement | null>(null)
  const [footer, setFooter] = useState<HTMLElement | null>(null)
  return (
    <Sheet open onOpenChange={open => !open && onClose()}>
      <SheetContent size="xlarge" className="p-0 sm:max-w-[1040px]">
        <div className="flex h-full w-full flex-col">
          <SheetHeader className="border-b-[0.5px] border-foreground/[0.102] px-6 pb-4 pt-4">
            <SheetTitle>{title}</SheetTitle>
            <SheetDescription>{description}</SheetDescription>
          </SheetHeader>
          <div className="flex min-h-0 flex-1">
            <div className="min-w-0 flex-1 overflow-y-auto px-6 py-5">
              <ChargeSlotsContext.Provider value={{ aside, footer }}>
                <div className="space-y-5">{children}</div>
              </ChargeSlotsContext.Provider>
            </div>
            <aside
              ref={setAside}
              className="hidden w-[340px] shrink-0 overflow-y-auto border-l-[0.5px] border-foreground/[0.102] bg-foreground/[0.02] px-5 py-5 lg:block"
            />
          </div>
          <div
            ref={setFooter}
            className="flex justify-end gap-2.5 border-t-[0.5px] border-foreground/[0.102] p-3 [&>div]:pt-0"
          />
        </div>
      </SheetContent>
    </Sheet>
  )
}

/** A field of a slide-out: its label above it, as the app's forms. */
const SheetField = ({
  label,
  description,
  children,
}: {
  label: string
  description?: string
  children: ReactNode
}) => (
  <div className="space-y-1">
    <Label className={FIELD_LABEL}>{label}</Label>
    {children}
    {description && <p className={FIELD_HINT}>{description}</p>}
  </div>
)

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

/** A new fee in a slide-out: its name (or the product it reuses) as a field, then its price. */
const NewFeeInSheet = ({
  currency,
  cadence,
  familyLocalId,
  startProduct,
  startName,
  onClose,
  onSave,
}: {
  currency: string
  cadence: BillingPeriod
  familyLocalId?: string
  startProduct?: ProductWithPrice
  startName?: string
  onClose: () => void
  onSave: (fee: FeeDraft) => void
}) => {
  const [name, setName] = useState(startName ?? '')
  const product = startProduct?.product
  return (
    <>
      <div className="grid gap-4 sm:grid-cols-2">
        {product ? (
          <SheetField label="Product" description={`Priced in ${currency}`}>
            <div className="flex h-9 items-center gap-2 rounded-md border border-input bg-foreground/[0.02] px-3 text-sm text-foreground">
              <ProductIcon icon={product.icon} color={product.color} size="sm" />
              <span className="min-w-0 flex-1 truncate">{product.name}</span>
            </div>
          </SheetField>
        ) : (
          <SheetField label="Name" description={`Priced in ${currency}`}>
            <Input
              autoFocus
              value={name}
              onChange={e => setName(e.target.value)}
              placeholder="e.g. Onboarding, Support"
            />
          </SheetField>
        )}
      </div>
      <NewChargeForm
        identity="outside"
        currency={currency}
        cadence={cadence}
        familyLocalId={familyLocalId}
        context={currency}
        submitLabel="Add fee"
        initialProduct={startProduct}
        initialName={product ? '' : name}
        onCancel={onClose}
        onSubmit={({ name: chargeName, product: reused, charge }) => {
          const stored = priced(charge)
          if (stored && chargeName) onSave({ name: chargeName, productId: reused?.id, ...stored })
        }}
      />
    </>
  )
}

const ChargeDialog = ({
  title,
  description,
  onClose,
  children,
}: {
  title: string
  description: string
  onClose: () => void
  children: ReactNode
}) => (
  <Dialog open onOpenChange={open => !open && onClose()}>
    <DialogContent className="max-h-[90vh] max-w-[min(66rem,calc(100vw-2rem))] overflow-y-auto">
      <DialogHeader>
        <DialogTitle>{title}</DialogTitle>
        <DialogDescription>{description}</DialogDescription>
      </DialogHeader>
      <div className="space-y-4">{children}</div>
    </DialogContent>
  </Dialog>
)

// --- A custom price: the charge's kind stays its own ---

interface CustomPriceProps {
  name: string
  currency: string
  cadence: BillingPeriod
  lock: ChargeLock
  product: ChargeBodyContext
  initial: StoredCharge
  onClose: () => void
  onSave: (charge: StoredCharge) => void
}

export const CustomPriceForm = ({
  name,
  currency,
  cadence,
  lock,
  product,
  initial,
  onClose,
  onSave,
}: CustomPriceProps) => (
  <>
    {!useChargeSlots() && <FixedName name={name} chip={`Custom price · ${currency}`} />}
    <ChargeForm
      currency={currency}
      cadence={cadence}
      name={name}
      lock={lock}
      product={product}
      newProduct={false}
      initial={initial}
      submitLabel="Save price"
      onCancel={onClose}
      onSubmit={result => {
        const charge = priced(result)
        if (charge) onSave(charge)
      }}
    />
  </>
)

export const CustomPriceDialog = (props: CustomPriceProps) => (
  <ChargeDialog
    title="Custom price"
    description="Priced for this subscription only; the plan keeps its own price."
    onClose={props.onClose}
  >
    <CustomPriceForm {...props} />
  </ChargeDialog>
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
  onClose: () => void
  onSave: (override: ComponentOverride) => void
}

export const PlanChargePriceForm = ({
  component,
  price,
  override,
  currency,
  onClose,
  onSave,
}: PlanChargePriceProps) => {
  const { feeType, structural, lock } = useChargeLock(component)
  const metric = useComponentMetric(structural.metricId)
  const name = override?.name || component.name
  const initial: StoredCharge = override
    ? { feeType: override.feeType, formData: override.formData }
    : {
        feeType,
        formData: {
          ...buildDefaults(feeType, price),
          metricId: structural.metricId,
          slotUnitName: structural.slotUnitName,
          quantityId: structural.quantityId,
          billingType: structural.billingType,
        },
      }
  return (
    <CustomPriceForm
      name={name}
      currency={currency}
      cadence={price && hasTerm(price) ? price.cadence : BillingPeriod.MONTHLY}
      lock={lock ?? { feeType }}
      product={{ metric, metricId: structural.metricId, slotUnitName: structural.slotUnitName }}
      initial={initial}
      onClose={onClose}
      onSave={charge =>
        onSave({ componentId: component.id, name, productId: component.productId, ...charge })
      }
    />
  )
}

export const PlanChargePriceDialog = (props: PlanChargePriceProps) => (
  <ChargeDialog
    title="Custom price"
    description="Priced for this customer only; the plan keeps its own price."
    onClose={props.onClose}
  >
    <PlanChargePriceForm {...props} />
  </ChargeDialog>
)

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
  onClose: () => void
  onSave: (fee: FeeDraft | F) => void
}

/**
 * "Add a fee": an existing product of the family, reused, or a new charge by name; either way the
 * fee bills it any way. With `fee`, that fee's name and price.
 */
export const FeeForm = <F extends FeeDraft>({
  fee,
  renamable = true,
  currency,
  cadence,
  familyLocalId,
  startProduct,
  startName,
  onClose,
  onSave,
}: FeeProps<F>) =>
  fee ? (
    <EditFee
      fee={fee}
      renamable={renamable}
      currency={currency}
      cadence={cadence}
      familyLocalId={familyLocalId}
      onClose={onClose}
      onSave={onSave}
    />
  ) : (
    <NewFeeForm
      currency={currency}
      cadence={cadence}
      familyLocalId={familyLocalId}
      startProduct={startProduct}
      startName={startName}
      onClose={onClose}
      onSave={onSave}
    />
  )

const NewFeeForm = ({
  currency,
  cadence,
  familyLocalId,
  startProduct,
  startName,
  onClose,
  onSave,
}: {
  currency: string
  cadence: BillingPeriod
  familyLocalId?: string
  startProduct?: ProductWithPrice
  startName?: string
  onClose: () => void
  onSave: (fee: FeeDraft) => void
}) =>
  useChargeSlots() ? (
    <NewFeeInSheet
      currency={currency}
      cadence={cadence}
      familyLocalId={familyLocalId}
      startProduct={startProduct}
      startName={startName}
      onClose={onClose}
      onSave={onSave}
    />
  ) : (
    <NewChargeForm
      currency={currency}
      cadence={cadence}
      familyLocalId={familyLocalId}
      context={currency}
      submitLabel="Add fee"
      initialProduct={startProduct}
      initialName={startName}
      onCancel={onClose}
      onSubmit={({ name, product, charge }) => {
        const stored = priced(charge)
        if (stored && name) onSave({ name, productId: product?.id, ...stored })
      }}
    />
  )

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

export const FeeDialog = <F extends FeeDraft>(props: FeeProps<F>) => (
  <ChargeDialog
    title={props.fee ? 'Edit fee' : 'Add a fee'}
    description={
      props.fee
        ? 'A fee added on top of the plan.'
        : 'Type a name: reuse one of the products it finds, or price a new charge.'
    }
    onClose={props.onClose}
  >
    <FeeForm {...props} />
  </ChargeDialog>
)

const EditFee = <F extends FeeDraft>({
  fee,
  renamable,
  currency,
  cadence,
  familyLocalId,
  onClose,
  onSave,
}: {
  fee: F
  renamable: boolean
  currency: string
  cadence: BillingPeriod
  familyLocalId?: string
  onClose: () => void
  onSave: (fee: F) => void
}) => {
  const [name, setName] = useState(fee.name)
  const metricId = fee.formData.metricId as string | undefined
  const metric = useComponentMetric(metricId)
  const inSheet = Boolean(useChargeSlots())

  return (
    <>
      {inSheet ? (
        renamable && (
          <div className="grid gap-4 sm:grid-cols-2">
            <SheetField label="Name" description={`Priced in ${currency}`}>
              <Input value={name} onChange={e => setName(e.target.value)} />
            </SheetField>
          </div>
        )
      ) : renamable ? (
        <div className="flex items-end gap-3">
          <ChargeNameInput value={name} onChange={setName} autoFocus />
          <ContextChip>{currency}</ContextChip>
        </div>
      ) : (
        <FixedName name={fee.name} chip={currency} />
      )}
      <ChargeForm
        currency={currency}
        cadence={cadence}
        name={name.trim() || fee.name}
        product={{
          metric,
          metricId,
          slotUnitName: fee.formData.slotUnitName as string | undefined,
        }}
        initial={{
          feeType: fee.feeType,
          formData: { term: termFormValue(cadence), ...fee.formData },
        }}
        familyLocalId={familyLocalId}
        submitLabel="Save fee"
        onCancel={onClose}
        onSubmit={result => {
          const charge = priced(result)
          if (charge) onSave({ ...fee, name: name.trim() || fee.name, ...charge })
        }}
      />
    </>
  )
}
