import { Button, Form, SidePanelSection } from '@md/ui'
import { XIcon } from 'lucide-react'
import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { useWatch } from 'react-hook-form'

import { termFormValue } from '@/features/plans/currencies/priceCells'
import { feeTypeToHuman } from '@/features/plans/pricecomponents/utils'
import { feeTypeFromPrice } from '@/features/pricing/conversions'
import {
  buildDefaults,
  extractStructuralInfo,
  feeTypeOfStructure,
  protoFeeTypeToComponentFeeType,
} from '@/features/pricing/formData'
import { ProductIcon } from '@/features/productCatalog/items/ProductIcon'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useQuery } from '@/lib/connectrpc'
import { listProductsWithPrices } from '@/rpc/api/products/v1/products-ProductsService_connectquery'

import { CatalogProductPicker } from './CatalogProductPicker'
import { ChargeSections } from './ChargeSections'
import {
  ChargeBody,
  ChargeLayout,
  ChargeNameInput,
  ContextChip,
  FormFooter,
  KindPicker,
  useChargeSlots,
} from './InlineChargeFields'
import { PreviewNote } from './InvoicePreview'
import { SEATS_UNCOUNTED } from './QuantityField'
import { compileCharge, decompileCharge } from './compile'
import { kindOf, pickKind, valuesForKind } from './kinds'
import { useChargeForm } from './useChargeForm'

import type { ChargeSectionsSlots } from './ChargeSections'
import type { ChargeBodyContext } from './InlineChargeFields'
import type { ChargeLock, ChargeShape, ChargeValues, CompiledCharge } from './compile'
import type { ChargeKind } from './kinds'
import type { ComponentFeeType } from '@/features/pricing/conversions'
import type { StructuralInfo } from '@/features/pricing/formData'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { Product, ProductWithPrice } from '@/rpc/api/products/v1/models_pb'
import type { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

// The charge form without a plan around it: what it charges for, then its fields, beside the line
// it puts on an invoice. The plan editor, subscriptions, quotes and add-ons price their charges
// with it.

/** A charge as callers keep it: the fee type and form data conversions.ts builds requests from. */
export interface StoredCharge {
  feeType: ComponentFeeType
  formData: Record<string, unknown>
}

/** What the form saves: a priced charge, or (plans only) the product with no price. */
export type ChargeFormResult =
  { included: true } | ({ included: false; kind: ChargeKind; shape: ChargeShape } & CompiledCharge)

export interface ChargeFormState {
  kind?: ChargeKind
  values: ChargeValues
}

/** The form as it stands, for a container that shows what it makes (a summary, a discount). */
export interface ChargeFormSnapshot {
  kind?: ChargeKind
  shape: ChargeShape
  /** Its values compiled as they stand, unchecked; none before a kind is picked. */
  compiled?: CompiledCharge
  /** Changed from what it opened on. */
  dirty: boolean
}

/** Stable text of form data for comparing (bigints as text). */
const fingerprint = (value: unknown) =>
  JSON.stringify(value, (_, v) => (typeof v === 'bigint' ? v.toString() : v))

const compiledOrNone = (
  shape: ChargeShape,
  values: ChargeValues,
  lock?: ChargeLock
): CompiledCharge | undefined => {
  try {
    return compileCharge(shape, values, lock)
  } catch {
    return undefined
  }
}

export interface ChargeFormProps {
  currency: string
  /** The cadence a recurring charge bills on, until changed beside its amount. */
  cadence: BillingPeriod
  /** The charge's name, its invoice line's in the preview. */
  name?: string
  /** A charge whose shape is fixed (a fee overridden): only the kinds compiling to it are offered. */
  lock?: ChargeLock
  /** The fixed shape's metric and seat label, shown read-only. */
  product?: ChargeBodyContext
  /** The charge's metric and seat quantity are picked in the form. Default: no `lock`. */
  newProduct?: boolean
  /** The charge it starts from; none: a new charge, priced once its kind is picked. */
  initial?: StoredCharge
  /** Where a new usage product's metric is picked from. */
  familyLocalId?: string
  /** "Included, no charge": offered, shown greyed out, or (default) not shown. */
  includable?: boolean | 'disabled'
  /** Opens on "Included, no charge" (a plan charge without a price). */
  startsIncluded?: boolean
  /**
   * "Usage levels" is offered and keeps several levels, the customer picking one (a plan's
   * charge). Default: a capacity charge prices its one level, and is not offered otherwise.
   */
  manyLevels?: boolean
  /** "Credits" is offered, as an add-on sells them. */
  creditPack?: boolean
  /** Kinds not offered here, e.g. seats on an add-on. */
  hiddenKinds?: ChargeKind[]
  /** Between the kind picker and the fields: notes and warnings. */
  notice?: ReactNode | ((state: ChargeFormState) => ReactNode)
  submitLabel: string
  pending?: boolean
  remove?: { label: string; onClick: () => void; disabled?: boolean }
  onCancel: () => void
  onSubmit: (result: ChargeFormResult) => void | Promise<unknown>
  /** `sections`: the side panel's sections (ConfigurePricePanel); default: in place. */
  layout?: 'inline' | 'sections'
  /** In sections: the name field, the currency's note, the plan's cadence, the panel's sections. */
  sections?: ChargeSectionsSlots
  /** Shown, not edited: every field disabled (a catalog price looked at). */
  readOnly?: boolean
  /** Told each time the form changes. */
  onStateChange?: (snapshot: ChargeFormSnapshot) => void
}

const START: ChargeShape = {
  source: 'fixed',
  model: 'flat',
  recurrence: 'recurring',
  billing: 'advance',
}

const INCLUDED_NOTE =
  'Included in every currency. Its features come with the plan, nothing is billed.'

/** One charge's kind and price, in one currency. */
export const ChargeForm = ({
  currency,
  cadence,
  name,
  lock,
  product = {},
  newProduct = !lock,
  initial,
  familyLocalId,
  includable = false,
  startsIncluded = false,
  manyLevels = false,
  creditPack = false,
  hiddenKinds = [],
  notice,
  submitLabel,
  pending,
  remove,
  onCancel,
  onSubmit,
  layout = 'inline',
  sections,
  readOnly = false,
  onStateChange,
}: ChargeFormProps) => {
  // Read once: the form keeps its own state from there.
  const [start] = useState(() =>
    initial
      ? decompileCharge(initial.feeType, {
          ...initial.formData,
          term: initial.formData.term ?? termFormValue(cadence),
        })
      : undefined
  )
  const [shape, setShape] = useState<ChargeShape>(start?.shape ?? START)
  const [included, setIncluded] = useState(startsIncluded)
  const [picked, setPicked] = useState<ChargeKind>()
  const methods = useChargeForm({
    shape,
    defaultValues: start?.values ?? {
      ...valuesForKind('fixed', START, {}),
      term: termFormValue(cadence),
    },
    currency,
    newProduct,
  })
  const values = (useWatch({ control: methods.control }) ?? {}) as ChargeValues
  // A stored charge reads as what it is; a new one waits for its kind.
  const kind: ChargeKind | undefined = included
    ? 'included'
    : (picked ?? (start ? kindOf(shape) : undefined))

  // What it opened on, compiled: changes are measured against it.
  const [opened] = useState(() =>
    start ? fingerprint(compiledOrNone(start.shape, start.values, lock)) : undefined
  )
  useEffect(() => {
    if (!onStateChange) return
    const compiled = kind && !included ? compiledOrNone(shape, values, lock) : undefined
    onStateChange({
      kind,
      shape,
      compiled,
      dirty:
        picked !== undefined || included !== startsIncluded || fingerprint(compiled) !== opened,
    })
    // Told on a change of the form, not of the callback.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [kind, shape, values, included, picked])

  const pick = (next: ChargeKind) => {
    if (next === 'included') return setIncluded(true)
    const current = methods.getValues() as ChargeValues
    const picking = pickKind(next, lock, current, shape)
    if (!picking) return
    methods.reset({ ...picking.values, term: current.term ?? termFormValue(cadence) })
    setShape(picking.shape)
    setPicked(next)
    setIncluded(false)
  }

  // A new seat quantity is made by its own Create click: until then there is nothing to save.
  const seatsUncounted =
    newProduct && !!kind && !included && shape.source === 'seats' && !values.quantityId
  const blocker = !kind
    ? 'Pick what it charges for first'
    : seatsUncounted
      ? SEATS_UNCOUNTED
      : undefined

  const slots = useChargeSlots()
  const cancelVariant = slots?.panel ? 'ghost' : slots ? 'secondary' : 'ghost'
  const run = (result: ChargeFormResult) =>
    void Promise.resolve(onSubmit(result)).catch(() => undefined)
  const submit = () => {
    if (included) return run({ included: true })
    methods.handleSubmit(data => {
      if (!kind) return
      run({ included: false, kind, shape, ...compileCharge(shape, data as ChargeValues, lock) })
    })()
  }

  const actions = (
    <>
      <Button
        type="button"
        variant={cancelVariant}
        size="sm"
        onClick={onCancel}
        className={slots?.panel ? 'text-muted-foreground' : undefined}
      >
        Cancel
      </Button>
      {/* Shown from the start, so the form reads as one that can be completed: until a kind is
          picked it is disabled, its tooltip saying what is missing. */}
      <Button
        type="button"
        variant="primary"
        size="sm"
        disabled={pending || !!blocker}
        title={blocker}
        onClick={submit}
        data-panel-primary={slots?.panel ? '' : undefined}
      >
        {submitLabel}
      </Button>
    </>
  )

  const lead = (
    <>
      <KindPicker
        kind={kind}
        lock={lock}
        unavailable={includable === 'disabled' ? ['included'] : []}
        hidden={[
          ...(includable ? [] : (['included'] as ChargeKind[])),
          ...(manyLevels ? [] : (['levels'] as ChargeKind[])),
          ...hiddenKinds,
        ]}
        extra={creditPack ? ['credit'] : []}
        onPick={pick}
      />
      {typeof notice === 'function' ? notice({ kind, values }) : notice}
    </>
  )

  const sectioned = layout === 'sections'
  if (!kind || included) {
    if (sectioned)
      return (
        <ChargeLayout footer={<FormFooter>{actions}</FormFooter>}>
          {sections?.notice}
          {sections?.name}
          <SidePanelSection title="Price">
            {lead}
            {included && <p className="text-[13px] text-muted-foreground">{INCLUDED_NOTE}</p>}
          </SidePanelSection>
        </ChargeLayout>
      )
    return (
      <ChargeLayout
        preview={<PreviewNote name={name} included={included} />}
        footer={
          <FormFooter
            leading={!kind && <FooterHint>Pick what it charges for to continue.</FooterHint>}
          >
            {actions}
          </FormFooter>
        }
      >
        {lead}
        {included && (
          <p className="rounded-md border border-border bg-background px-3 py-2 text-sm text-muted-foreground">
            {INCLUDED_NOTE}
          </p>
        )}
      </ChargeLayout>
    )
  }
  if (sectioned)
    return (
      <Form {...methods}>
        <ChargeSections
          shape={shape}
          onShapeChange={setShape}
          methods={methods}
          currency={currency}
          term={cadence}
          lock={lock}
          context={product}
          newProduct={newProduct}
          familyLocalId={familyLocalId}
          manyLevels={manyLevels}
          // A charge of fixed kind is priced by its model; a new one picks its kind first.
          lead={lock || readOnly ? undefined : lead}
          slots={sections}
          readOnly={readOnly}
          footer={{ remove, actions }}
        />
      </Form>
    )
  return (
    <Form {...methods}>
      <ChargeBody
        shape={shape}
        onShapeChange={setShape}
        methods={methods}
        currency={currency}
        term={cadence}
        lock={lock}
        context={product}
        newProduct={newProduct}
        familyLocalId={familyLocalId}
        manyLevels={manyLevels}
        name={name}
        lead={lead}
        footer={{ remove, actions }}
      />
    </Form>
  )
}

/**
 * How a plan charge bills, from its own structure (its first price's kind for a server sending
 * none): its fee type, metric or seat quantity, and the lock keeping a fee of it to that shape.
 */
export const useChargeLock = (component: PriceComponent) =>
  useMemo(() => {
    const first = component.prices[0]
    const feeType: ComponentFeeType =
      feeTypeOfStructure(component.feeStructure) ?? (first ? feeTypeFromPrice(first) : 'rate')
    const structural: StructuralInfo = extractStructuralInfo(feeType, component.feeStructure)
    const lock: ChargeLock | undefined = component.feeStructure
      ? { feeType, billingType: structural.billingType as ChargeLock['billingType'] }
      : undefined
    return { feeType, structural, lock }
  }, [component.prices, component.feeStructure])

/**
 * The charge a reused product starts from: how its charges bill it when they all agree. It is
 * no lock: a charge of the product may bill it any other way.
 */
export const productCharge = (
  item: Pick<ProductWithPrice, 'product' | 'latestPrice'>
): { initial: StoredCharge } | undefined => {
  const product = item.product
  if (!product) return undefined
  // A product made before it kept its fee type (e.g. seeded) reads as its price, as a plan
  // charge does without a structure (useChargeLock).
  const feeType =
    product.feeType !== undefined
      ? protoFeeTypeToComponentFeeType(product.feeType)
      : item.latestPrice
        ? feeTypeFromPrice(item.latestPrice)
        : undefined
  if (!feeType) return undefined
  const structural = extractStructuralInfo(feeType, product.feeStructure)
  return {
    initial: {
      feeType,
      formData: {
        ...buildDefaults(feeType, item.latestPrice ?? undefined, false, structural.usageModel),
        metricId: structural.metricId,
        slotUnitName: structural.slotUnitName,
        quantityId: structural.quantityId,
        billingType: structural.billingType,
      },
    },
  }
}

/** A new charge: its name, and the existing product it reuses (none: one is made from it). */
export interface NewCharge {
  name: string
  product?: Product
  charge: ChargeFormResult
}

export interface NewChargeFormProps {
  currency: string
  cadence: BillingPeriod
  /** Where reused products and a new usage product's metric are picked from. */
  familyLocalId?: string
  /** Suggests products of every family, not only `familyLocalId`'s (the plan editor's). */
  anyFamily?: boolean
  /** Beside the name: what the charge is priced for ("Every option · EUR"). */
  context: ReactNode
  /** "Included, no charge" is offered: a product with no price, reused or new (plans only). */
  includable?: boolean
  /** "Usage levels" is offered, with several levels (plans only); see ChargeFormProps. */
  manyLevels?: boolean
  /** "Credits" is offered, as an add-on sells them. */
  creditPack?: boolean
  /** Kinds not offered here, e.g. seats on an add-on. */
  hiddenKinds?: ChargeKind[]
  namePlaceholder?: string
  submitLabel: string
  pending?: boolean
  /** Starts on a product already picked (reused), e.g. from a product list shown first. */
  initialProduct?: ProductWithPrice
  /** Starts with this name typed, e.g. what was searched for before choosing a new charge. */
  initialName?: string
  /**
   * The product or name is picked outside the form (a slide-out's own fields): `initialProduct`
   * and `initialName` are then followed as they change, and the form shows no name of its own.
   */
  identity?: 'own' | 'outside'
  onCancel: () => void
  onSubmit: (charge: NewCharge) => void | Promise<unknown>
}

/** "Add a charge": a name, or an existing product of the family to reuse, then its price. */
export const NewChargeForm = ({
  currency,
  cadence,
  familyLocalId,
  anyFamily = false,
  context,
  includable = false,
  manyLevels = false,
  creditPack = false,
  hiddenKinds = [],
  namePlaceholder = 'e.g. API calls, Seats',
  submitLabel,
  pending,
  initialProduct,
  initialName = '',
  identity = 'own',
  onCancel,
  onSubmit,
}: NewChargeFormProps) => {
  const outside = identity === 'outside'
  const [ownName, setName] = useState(initialName)
  const [ownPicked, setPicked] = useState<ProductWithPrice | undefined>(initialProduct)
  const name = outside ? initialName : ownName
  const picked = outside ? initialProduct : ownPicked
  const cancelVariant = useChargeSlots() ? 'secondary' : 'ghost'
  const query = useDebounceValue(name.trim(), 250)
  const suggestions = useQuery(
    listProductsWithPrices,
    {
      currency,
      query: query || undefined,
      familyLocalId: anyFamily ? undefined : familyLocalId,
      pagination: { perPage: 5, page: 0 },
    },
    { enabled: !outside && !picked && query.length > 1 }
  ).data?.products

  const product = picked?.product
  const shown = (suggestions ?? []).filter(item => item.product)
  // Keyed by product below: computed once per pick.
  const reused = useMemo(() => (picked ? productCharge(picked) : undefined), [picked])
  const chargeName = product?.name ?? name.trim()

  return (
    <>
      {!outside && (
        <div className="flex items-end gap-3">
          {product ? (
            <div className="min-w-0 flex-1">
              <span className="inline-flex h-9 items-center gap-1.5 rounded-md border border-border bg-muted/40 pl-1 pr-2.5 text-sm font-medium text-foreground">
                <ProductIcon icon={product.icon} color={product.color} size="sm" />
                {product.name}
                <button
                  type="button"
                  aria-label="Charge for another product"
                  className="text-muted-foreground hover:text-foreground"
                  onClick={() => setPicked(undefined)}
                >
                  <XIcon size={12} />
                </button>
              </span>
            </div>
          ) : (
            <>
              <ChargeNameInput
                value={name}
                onChange={setName}
                placeholder={namePlaceholder}
                autoFocus
              />
              <CatalogProductPicker
                currency={currency}
                familyLocalId={anyFamily ? undefined : familyLocalId}
                onPick={setPicked}
              />
            </>
          )}
          <ContextChip>{context}</ContextChip>
        </div>
      )}

      {!outside && !product && shown.length > 0 && (
        <ul aria-label="Reuse a product" className="flex flex-wrap gap-1.5">
          {shown.map(item => (
            <li key={item.product!.id}>
              <button
                type="button"
                onClick={() => setPicked(item)}
                className="inline-flex items-center gap-1.5 rounded-full border border-border py-0.5 pl-0.5 pr-2.5 text-xs text-muted-foreground transition-colors hover:border-muted-foreground/40 hover:text-foreground"
              >
                <ProductIcon
                  icon={item.product!.icon}
                  color={item.product!.color}
                  size="sm"
                  className="rounded-full"
                />
                Reuse “{item.product!.name}”
                {item.product!.feeType !== undefined && (
                  <span className="text-muted-foreground/70">
                    · {feeTypeToHuman(protoFeeTypeToComponentFeeType(item.product!.feeType))}
                  </span>
                )}
              </button>
            </li>
          ))}
        </ul>
      )}

      {product || name.trim() ? (
        <ChargeForm
          key={product?.id ?? 'new'}
          currency={currency}
          cadence={cadence}
          name={chargeName}
          initial={
            reused && {
              ...reused.initial,
              formData: { ...reused.initial.formData, term: termFormValue(cadence) },
            }
          }
          familyLocalId={familyLocalId}
          includable={includable}
          manyLevels={manyLevels}
          creditPack={creditPack}
          hiddenKinds={hiddenKinds}
          notice={
            product && (
              <p className="text-xs text-muted-foreground">Reuses the product and its features.</p>
            )
          }
          submitLabel={submitLabel}
          pending={pending}
          onCancel={onCancel}
          onSubmit={charge => onSubmit({ name: chargeName, product, charge })}
        />
      ) : (
        // The form's frame before it is named, so naming it moves nothing.
        <ChargeLayout
          preview={<PreviewNote />}
          footer={
            <FormFooter
              leading={outside ? undefined : <FooterHint>Name it to continue.</FooterHint>}
            >
              <Button type="button" variant={cancelVariant} size="sm" onClick={onCancel}>
                Cancel
              </Button>
              {/* Disabled until it is named: the form shows from the start how it ends. */}
              <Button
                type="button"
                variant="primary"
                size="sm"
                disabled
                title={
                  outside ? 'Choose a product, or create a new charge, first' : 'Name it first'
                }
              >
                {submitLabel}
              </Button>
            </FormFooter>
          }
        >
          <p className="text-xs text-muted-foreground">
            {outside
              ? 'Choose a product, or create a new charge, to price it.'
              : 'Name a new product, or pick one from the catalog, to price it.'}
          </p>
        </ChargeLayout>
      )}
    </>
  )
}

const FooterHint = ({ children }: { children: ReactNode }) => (
  <p className="text-xs text-muted-foreground">{children}</p>
)
