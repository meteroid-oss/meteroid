import { skipToken } from '@connectrpc/connect-query'
import {
  Button,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  SidePanel,
  SidePanelBody,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
  cn,
  useSidePanel,
} from '@md/ui'
import { Info, Minus, Plus } from 'lucide-react'
import { useId, useState, type ReactNode } from 'react'

import { metricUnitFromProto, unitPlural } from '@/features/billing/metrics/units'
import { ChargeForm } from '@/features/plans/charges/ChargeForm'
import { FieldChoice } from '@/features/plans/charges/ChargeSections'
import { ChargeSlotsContext } from '@/features/plans/charges/InlineChargeFields'
import {
  FIELD_BOX,
  FIELD_INPUT,
  FIELD_SELECT,
  FieldBox,
  PanelRow,
  PanelRows,
  PanelValue,
} from '@/features/plans/charges/fieldParts'
import { singular } from '@/features/plans/charges/summary'
import { termPer } from '@/features/plans/currencies/priceCells'
import { formDataToPrice } from '@/features/pricing'
import {
  chargeOfPrice,
  discountedCharge,
  productPriceChoices,
  singleAmount,
  validPercent,
} from '@/features/pricing/configure/priceChoices'
import { PriceText } from '@/features/pricing/lines/LinesTable'
import { feeFigures } from '@/features/quotes/editor/lineFigures'
import { useQuery } from '@/lib/connectrpc'
import { getPriceBillingLabel, priceToSubscriptionFee } from '@/lib/mapping/priceToSubscriptionFee'
import { listPricesByProduct } from '@/rpc/api/prices/v1/prices-PricesService_connectquery'
import { formatCurrencyNoRounding, formatUsage } from '@/utils/numbers'

import type {
  ChargeFormResult,
  ChargeFormSnapshot,
  StoredCharge,
} from '@/features/plans/charges/ChargeForm'
import type { ChargeBodyContext } from '@/features/plans/charges/InlineChargeFields'
import type { ChargeLock } from '@/features/plans/charges/compile'
import type { ComponentFeeType } from '@/features/pricing/conversions'
import type { StructuralInfo } from '@/features/pricing/formData'
import type { Price } from '@/rpc/api/prices/v1/models_pb'
import type { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

// "Configure price": one side panel for a line's price wherever a deal prices it (a new
// subscription, a quote, a phase, an amendment). Beside the form, the line's prices: its own, the
// plan's, and the product's others in the deal's currency; one is picked as it is, or a new one
// priced from it. The form is the plan editor's (ChargeForm), its kind fixed, in sections; under it
// the line's discount and what the deal holds of it (seats, a level, a quantity).

/** What the line bills after the panel. */
export type PanelPrice =
  /** Its price as it was (its quantities, name or discount may have changed). */
  | { kind: 'unchanged' }
  /** The list price: the plan's (or the add-on's) own, no custom price. */
  | { kind: 'list' }
  /** An existing price of the product, as it is. */
  | { kind: 'existing'; price: Price; charge: StoredCharge }
  /** A new price. */
  | { kind: 'new'; charge: StoredCharge }

/** What the deal holds of the line, set in "On this subscription". */
export type LineQuantity =
  | { kind: 'seats'; value?: number; unit: string; min?: number; max?: number }
  | { kind: 'level'; value?: bigint; levels: { value: bigint; label: string; price: Price }[] }
  | { kind: 'count'; value: number; max?: number }

export type QuantityValue =
  | { kind: 'seats'; value?: number }
  | { kind: 'level'; value?: bigint }
  | { kind: 'count'; value: number }

export interface PanelResult {
  price: PanelPrice
  /** The name on the invoice. */
  name: string
  /** A quote line's discount, in percent ('' for none). */
  discount?: string
  quantity?: QuantityValue
}

export interface ConfigurePriceProps {
  /** The line: its name and what it is ("Seats · Growth plan"). */
  name: string
  context: string
  /** What the line is priced on, in the panel's words. */
  subject: 'subscription' | 'quote' | 'phase'
  currency: string
  /** The cadence a new price starts on. */
  cadence: BillingPeriod
  /** The cadence the plan bills on: a price on another is pointed out. */
  planCadence?: BillingPeriod
  feeType: ComponentFeeType
  /** The charge's kind, fixed; none: a new charge picks it. */
  lock?: ChargeLock
  structural?: Partial<StructuralInfo>
  product?: ChargeBodyContext
  /** The product its catalog prices are listed from. */
  productId?: string
  /** Where a new charge's metric is picked from. */
  familyLocalId?: string
  /** Its price now; none for a new line (it opens on `initial`, or a new price). */
  current?: {
    charge: StoredCharge
    /** "The plan's price", "Custom price", "Catalog price". */
    label: string
    custom: boolean
  }
  /** The list price, picked to drop a custom one: the plan's, or the add-on's. */
  list?: { price: Price; label: string }
  /** Prices of the product not to list (the plan's levels, chosen under the form). */
  exclude?: string[]
  /** More prices of the line to pick, before the product's (an add-on's other cadences). */
  others?: { label: string; prices: Price[] }
  /** A new line opens on this catalog price (its id); none: on its own price. */
  initial?: string
  /** The name on the invoice can change. */
  renamable?: boolean
  /** The price can't change here, why (a quote's add-on); its quantity and discount still can. */
  fixedPrice?: string
  /** `line`: a quote line's own percent; `price`: kept as a custom price (a subscription). */
  discount?: { mode: 'line'; value: string } | { mode: 'price' }
  quantity?: LineQuantity
  /** A new line: the primary's label ("Add product"). */
  adding?: string
  /** Back to the list price at once (a custom price shown). */
  onReset?: () => void
  onApply: (result: PanelResult) => void
  onClose: () => void
}

type Selected = 'own' | 'list' | string

const SUBJECT_WORDS: Record<ConfigurePriceProps['subject'], string> = {
  subscription: 'subscription',
  quote: 'quote',
  phase: 'phase',
}

export const ConfigurePricePanel = (props: ConfigurePriceProps) => {
  const {
    name: lineName,
    context,
    subject,
    currency,
    cadence,
    planCadence,
    feeType,
    lock,
    structural = {},
    product = {},
    productId,
    familyLocalId,
    current,
    list,
    exclude = [],
    others,
    initial,
    renamable = false,
    fixedPrice,
    discount,
    quantity,
    adding,
    onReset,
    onApply,
    onClose,
  } = props
  const [selected, setSelected] = useState<Selected>(initial ?? 'own')
  // The line's own price: what its form opens on, re-keyed for a new price started from another.
  const [own, setOwn] = useState<{
    start?: StoredCharge
    key: number
    /** A new price, started here. */
    fresh: boolean
    /** Changed, then another price looked at: `start` holds the changes. */
    edited?: boolean
    from?: string
  }>(() => ({ start: current?.charge, key: 0, fresh: !current && !initial }))
  const [snapshot, setSnapshot] = useState<ChargeFormSnapshot>()
  const [name, setName] = useState(lineName)
  const [percent, setPercent] = useState(discount?.mode === 'line' ? discount.value : '')
  const [count, setCount] = useState<QuantityValue | undefined>(() =>
    quantity ? ({ kind: quantity.kind, value: quantity.value } as QuantityValue) : undefined
  )
  const [footer, setFooter] = useState<HTMLElement | null>(null)

  const catalog = useQuery(listPricesByProduct, productId ? { productId } : skipToken).data?.prices
  const listed = [list?.price.id, ...exclude, ...(others?.prices.map(p => p.id) ?? [])].filter(
    (id): id is string => Boolean(id)
  )
  const choices = productPriceChoices(catalog ?? [], currency, feeType, listed)
  const pickable = [...(others?.prices ?? []), ...choices.usable]

  // The level chosen prices the plan's price of usage levels.
  const levelPrice =
    quantity?.kind === 'level' && count?.kind === 'level'
      ? quantity.levels.find(l => l.value === count.value)?.price
      : undefined
  const listPrice = levelPrice ?? list?.price
  const shownPrice: Price | undefined =
    selected === 'list' ? listPrice : pickable.find(p => p.id === selected)
  const readOnly = selected !== 'own' || Boolean(fixedPrice)
  const shownCharge: StoredCharge | undefined =
    selected === 'own' ? own.start : shownPrice && chargeOfPrice(shownPrice, feeType, structural)

  const asPrice = (charge: StoredCharge | undefined) => {
    if (!charge) return undefined
    try {
      return formDataToPrice(charge.feeType, charge.formData, currency)
    } catch {
      return undefined
    }
  }
  const levelUnits = unitPlural(metricUnitFromProto(product.metric))
  // A seat price reads per seat (its unit's name), not per unit.
  const seatWord = singular(structural.slotUnitName || product.slotUnitName || 'seat').toLowerCase()
  const words = (price: Price | undefined) => {
    if (!price) return undefined
    const text = feeFigures(priceToSubscriptionFee(price, {}), currency).unitPrice
    if (price.pricing.case === 'slotPricing') return text?.replace(/\bunit\b/, seatWord)
    // A level reads with what it includes: "$800.00 / month · 500 GB incl."
    if (price.pricing.case === 'capacityPricing')
      return `${text} / ${termPer(price.cadence)} · ${formatUsage(Number(price.pricing.value.included))} ${levelUnits} incl.`
    return text
  }
  const ownNow: StoredCharge | undefined =
    selected === 'own' && snapshot?.compiled
      ? { feeType: snapshot.compiled.feeType, formData: snapshot.compiled.formData }
      : own.start
  // What the line would bill, its discount (a subscription's) applied.
  const baseCharge = selected === 'own' ? ownNow : shownCharge
  const discounting =
    discount?.mode === 'price' && validPercent(percent) && baseCharge
      ? discountedCharge(baseCharge, percent)
      : undefined
  const billed = asPrice(discounting ?? baseCharge)

  const nameChanged = name.trim() !== '' && name.trim() !== lineName
  const percentChanged = percent.trim() !== (discount?.mode === 'line' ? discount.value : '').trim()
  const countChanged =
    count !== undefined && quantity !== undefined && count.value !== quantity.value
  const ownChanged = own.fresh || Boolean(own.edited) || Boolean(snapshot?.dirty)
  const priceChanged = selected !== 'own' || ownChanged
  const dirty = priceChanged || nameChanged || percentChanged || countChanged
  const percentInvalid = percent.trim() !== '' && !validPercent(percent)

  const startNew = () => {
    setOwn(prev => ({
      start: selected === 'own' ? (ownNow ?? prev.start) : shownCharge,
      key: prev.key + 1,
      fresh: true,
      from: selected === 'own' ? undefined : words(shownPrice),
    }))
    setSnapshot(undefined)
    setSelected('own')
  }
  // Another price looked at: the line's own keeps its changes, for coming back to it.
  const select = (next: Selected) => {
    if (next === selected) return
    if (selected === 'own' && snapshot?.dirty && ownNow) {
      setOwn(prev => ({ ...prev, start: ownNow, key: prev.key + 1, edited: true }))
    }
    setSnapshot(undefined)
    setSelected(next)
  }

  const pickLevel = (value: bigint) => {
    setCount({ kind: 'level', value })
    // Its own price is the plan's at the level, while it isn't changed.
    const price =
      quantity?.kind === 'level' ? quantity.levels.find(l => l.value === value)?.price : undefined
    if (price && selected === 'own' && !current?.custom && !ownChanged) {
      setOwn(prev => ({
        ...prev,
        start: chargeOfPrice(price, feeType, structural),
        key: prev.key + 1,
      }))
    }
  }

  const finish = (price: PanelPrice) => {
    // A subscription keeps its discount as a custom price: its amount less the percent.
    const kept: PanelPrice =
      discount?.mode === 'price' && validPercent(percent)
        ? (() => {
            const base =
              price.kind === 'new' || price.kind === 'existing'
                ? price.charge
                : price.kind === 'list'
                  ? listPrice && chargeOfPrice(listPrice, feeType, structural)
                  : own.start
            const charge = base && discountedCharge(base, percent)
            return charge ? { kind: 'new', charge } : price
          })()
        : price
    onApply({
      price: kept,
      name: name.trim() || lineName,
      discount: discount?.mode === 'line' ? percent.trim() : undefined,
      quantity: countChanged ? count : undefined,
    })
  }

  const submitOwn = (result: ChargeFormResult) => {
    if (result.included) return
    const charge = { feeType: result.feeType, formData: result.formData }
    // A line being added is priced by the form; one there keeps its price unless it changed.
    finish(ownChanged || nameChanged || adding ? { kind: 'new', charge } : { kind: 'unchanged' })
  }
  const submitPicked = () => {
    if (selected === 'own') return finish({ kind: 'unchanged' })
    if (selected === 'list') return finish({ kind: 'list' })
    if (shownPrice && shownCharge)
      finish({ kind: 'existing', price: shownPrice, charge: shownCharge })
  }

  const primary =
    adding ??
    (selected === 'own' && !ownChanged && !percentChanged && !nameChanged
      ? 'Done'
      : 'Use this price')
  const on = `On this ${SUBJECT_WORDS[subject]}`
  const cadenceOf = (price: Price | undefined) => (price ? getPriceBillingLabel(price) : undefined)
  // The footer reads what the line bills against the list price (or its price now).
  const fromPrice = list ? listPrice : asPrice(current?.charge)
  const fromWords = words(fromPrice)
  const fromLabel = !list
    ? 'Now'
    : list.label === "The add-on's price"
      ? 'Add-on price'
      : 'Plan price'
  const billedWords = words(billed)
  const changedFrom =
    !fromWords || billedWords !== fromWords || cadenceOf(billed) !== cadenceOf(fromPrice)

  const title = adding
    ? 'Configure price'
    : selected === 'own'
      ? own.fresh && current
        ? 'New price'
        : 'Configure price'
      : 'Price details'
  const tag =
    selected === 'own' ? (
      own.fresh && current ? (
        <Tag info>New</Tag>
      ) : current?.custom ? (
        <Tag info>Custom</Tag>
      ) : undefined
    ) : selected === 'list' ? undefined : (
      <Tag>Catalog</Tag>
    )

  const ownLabel = (() => {
    if (!own.fresh && !current) return undefined
    return selected === 'own' ? asPrice(ownNow) : asPrice(own.start)
  })()

  // A price shown as it is: said once, above the sections.
  const notice = readOnly ? (
    <p className="mt-4 flex items-start gap-2 rounded-md bg-foreground/[0.04] px-3 py-2.5 text-xs text-muted-foreground">
      <Info size={14} className="mt-px shrink-0" />
      <span>
        {fixedPrice ??
          (selected === 'list'
            ? `${list?.label ?? 'The list price'}, used as it is.`
            : 'A price from the catalog is used as it is.')}{' '}
        {!fixedPrice && (
          <button
            type="button"
            onClick={startNew}
            className="font-medium text-foreground underline decoration-dotted underline-offset-4"
          >
            Start a new price from it
          </button>
        )}
      </span>
    </p>
  ) : undefined

  const sections = (
    <>
      {discount &&
        (discount.mode === 'line' ||
          singleAmount(baseCharge ?? { feeType, formData: {} }) !== undefined) && (
          <DiscountSection
            value={percent}
            onChange={setPercent}
            invalid={percentInvalid}
            note={
              discount.mode === 'line'
                ? 'On this quote line'
                : discounting
                  ? `Saved as a custom price of ${formatCurrencyNoRounding(singleAmount(discounting) ?? '0', currency)}`
                  : 'Saved as a custom price'
            }
          />
        )}
      {quantity && count && (
        <QuantitySection
          title={on}
          quantity={quantity}
          value={count}
          onChange={setCount}
          onLevel={pickLevel}
        />
      )}
    </>
  )

  const nameId = useId()
  const nameEditable = renamable && selected === 'own' && !fixedPrice
  const nameSection = (
    <SidePanelSection title="On the invoice">
      <PanelRows>
        <PanelRow
          label="Name on the invoice"
          hint="What the line on the invoice reads"
          htmlFor={nameEditable ? nameId : undefined}
        >
          {nameEditable ? (
            <FieldBox>
              <input
                id={nameId}
                value={name}
                onChange={e => setName(e.target.value)}
                placeholder="e.g. Onboarding, Support"
                className={FIELD_INPUT}
                autoFocus={!current && !initial}
              />
            </FieldBox>
          ) : (
            <PanelValue>{name}</PanelValue>
          )}
        </PanelRow>
      </PanelRows>
    </SidePanelSection>
  )

  const formKey = selected === 'own' ? `own-${own.key}` : `pick-${selected}`
  const formProps = {
    currency,
    cadence,
    name: name.trim() || lineName,
    lock,
    product,
    familyLocalId,
    // A new charge is named first.
    pending: !current && renamable && !name.trim(),
    layout: 'sections' as const,
    sections: {
      notice,
      name: nameSection,
      // A new charge is named before it is priced.
      nameFirst: nameEditable && !current && !initial,
      planCadence,
      after: sections,
    },
    submitLabel: primary,
    onCancel: onClose,
  }

  return (
    <SidePanel open onOpenChange={open => !open && onClose()} size="lg" dirty={dirty}>
      <div className="flex min-h-0 w-full flex-1">
        {/* The line's prices: its own, the list price, the product's others. */}
        <aside className="hidden w-[300px] shrink-0 flex-col border-r-[0.5px] border-foreground/[0.1] bg-[hsl(240_4.8%_97.6%)] md:flex dark:bg-[hsl(40_3.5%_7.5%)]">
          <div className="flex shrink-0 flex-col gap-0.5 px-5 pb-3 pt-[18px]">
            <span className="truncate text-[15px] font-medium text-foreground">
              {name.trim() || lineName || 'New charge'}
            </span>
            <span className="truncate text-[13px] text-muted-foreground">{context}</span>
          </div>
          <div className="flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto px-3 pb-4">
            {(current || own.fresh) && (
              <RailGroup label={`This ${SUBJECT_WORDS[subject]}`}>
                <PriceChoice
                  selected={selected === 'own'}
                  onSelect={() => select('own')}
                  text={words(ownLabel)}
                  cadence={cadenceOf(ownLabel)}
                  sub={
                    own.fresh
                      ? own.from
                        ? `A new price, from ${own.from}`
                        : 'A new price'
                      : (current?.label ?? '')
                  }
                  tag={
                    own.fresh ? (
                      <Tag info>New</Tag>
                    ) : current?.custom ? (
                      <Tag info>Custom</Tag>
                    ) : undefined
                  }
                />
              </RailGroup>
            )}
            {listPrice && list && (
              <RailGroup label={list.label}>
                <PriceChoice
                  selected={selected === 'list'}
                  onSelect={() => select('list')}
                  text={words(listPrice)}
                  cadence={cadenceOf(listPrice)}
                  sub={`${cadenceOf(listPrice)} · ${listPrice.currency}`}
                />
              </RailGroup>
            )}
            {others && others.prices.length > 0 && (
              <RailGroup label={others.label}>
                {others.prices.map(price => (
                  <PriceChoice
                    key={price.id}
                    selected={selected === price.id}
                    onSelect={() => select(price.id)}
                    text={words(price)}
                    cadence={cadenceOf(price)}
                    sub={`${cadenceOf(price)} · ${price.currency}`}
                  />
                ))}
              </RailGroup>
            )}
            {(choices.usable.length > 0 || choices.otherCurrencies.length > 0) && (
              <RailGroup
                label={
                  others
                    ? 'Other prices of the product'
                    : current || own.fresh
                      ? 'Other prices of this product'
                      : 'Prices of this product'
                }
              >
                {choices.usable.map(price => (
                  <PriceChoice
                    key={price.id}
                    selected={selected === price.id}
                    onSelect={() => select(price.id)}
                    text={words(price)}
                    cadence={cadenceOf(price)}
                    sub={`${cadenceOf(price)} · ${price.currency}`}
                  />
                ))}
                {choices.otherCurrencies.map(price => (
                  <PriceChoice
                    key={price.id}
                    disabled
                    title={`In ${price.currency}: this ${SUBJECT_WORDS[subject]} is sold in ${currency}`}
                    text={words(price)}
                    cadence={cadenceOf(price)}
                    sub={`${cadenceOf(price)} · ${price.currency}`}
                    tag={<Tag>{price.currency}</Tag>}
                  />
                ))}
              </RailGroup>
            )}
          </div>
          {!fixedPrice && (
            <div className="shrink-0 border-t-[0.5px] border-foreground/[0.1] p-3">
              <Button
                type="button"
                variant="secondary"
                size="sm"
                hasIcon
                className="w-full"
                onClick={startNew}
              >
                <Plus size={14} />
                New price
              </Button>
            </div>
          )}
        </aside>

        <div className="flex min-w-0 flex-1 flex-col">
          <SidePanelHeader title={title} tag={tag} />
          <SidePanelBody>
            <ChargeSlotsContext.Provider value={{ footer: readOnly ? null : footer, panel: true }}>
              {selected === 'own' ? (
                <ChargeForm
                  key={formKey}
                  {...formProps}
                  initial={own.start}
                  readOnly={Boolean(fixedPrice)}
                  onStateChange={setSnapshot}
                  onSubmit={submitOwn}
                />
              ) : (
                <ChargeForm
                  key={formKey}
                  {...formProps}
                  initial={shownCharge}
                  readOnly
                  onSubmit={() => undefined}
                />
              )}
            </ChargeSlotsContext.Provider>
          </SidePanelBody>
          <SidePanelFooter
            status={
              fromWords || billedWords ? (
                <span className="truncate">
                  {fromWords ? (
                    <>
                      {fromLabel}{' '}
                      <span className="tabular-nums">
                        <PriceText text={fromWords} cadence={cadenceOf(fromPrice)} />
                      </span>
                    </>
                  ) : (
                    'Price'
                  )}
                  {billedWords && changedFrom && (
                    <>
                      {fromWords ? ' → ' : ' '}
                      <b className="font-medium tabular-nums text-foreground">
                        <PriceText text={billedWords} cadence={cadenceOf(billed)} />
                      </b>
                    </>
                  )}
                </span>
              ) : undefined
            }
          >
            {onReset && current?.custom && !adding && (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="text-muted-foreground"
                onClick={onReset}
              >
                Reset to the plan’s price
              </Button>
            )}
            {readOnly ? (
              <PickedActions label={primary} disabled={percentInvalid} onSubmit={submitPicked} />
            ) : (
              <div ref={setFooter} className="flex items-center gap-2" />
            )}
          </SidePanelFooter>
        </div>
      </div>
    </SidePanel>
  )
}

/** Cancel and the primary for a price picked as it is: no form to submit. */
const PickedActions = ({
  label,
  disabled,
  onSubmit,
}: {
  label: string
  disabled?: boolean
  onSubmit: () => void
}) => {
  const { requestClose } = useSidePanel()
  return (
    <div className="flex items-center gap-2">
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="text-muted-foreground"
        onClick={requestClose}
      >
        Cancel
      </Button>
      <Button
        type="button"
        variant="primary"
        size="sm"
        data-panel-primary
        disabled={disabled}
        onClick={onSubmit}
      >
        {label}
      </Button>
    </div>
  )
}

const Tag = ({ info = false, children }: { info?: boolean; children: ReactNode }) => (
  <span
    className={cn(
      'inline-flex h-5 shrink-0 items-center rounded px-1.5 text-[11px] font-medium',
      info ? 'bg-brand/10 text-brand' : 'bg-foreground/[0.06] text-muted-foreground'
    )}
  >
    {children}
  </span>
)

const RailGroup = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex flex-col gap-0.5 pt-2">
    <span className="px-2 pb-1 pt-1 text-xs text-muted-foreground">{label}</span>
    {children}
  </div>
)

/** One price beside the form: what it costs, its cadence and currency; picked, it fills the form. */
const PriceChoice = ({
  selected = false,
  disabled = false,
  onSelect,
  text,
  cadence,
  sub,
  tag,
  title,
}: {
  selected?: boolean
  disabled?: boolean
  onSelect?: () => void
  text?: string
  cadence?: string
  sub: string
  tag?: ReactNode
  title?: string
}) => (
  <button
    type="button"
    onClick={onSelect}
    disabled={disabled}
    title={title}
    aria-current={selected || undefined}
    className={cn(
      'relative flex w-full items-center gap-2 rounded-md px-2.5 py-2 text-left transition-colors',
      'hover:bg-foreground/[0.04] disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:bg-transparent',
      selected &&
        'bg-background shadow-[0_1px_1px_rgba(0,0,0,0.04)] ring-[0.5px] ring-foreground/[0.13] hover:bg-background dark:bg-foreground/[0.06] dark:shadow-[0_1px_1px_rgba(0,0,0,0.18)]'
    )}
  >
    {selected && (
      <span aria-hidden className="absolute inset-y-2 left-0 w-[2px] rounded-full bg-foreground" />
    )}
    <span className="flex min-w-0 flex-1 flex-col">
      <span className="truncate text-[13px] font-medium tabular-nums text-foreground">
        {text ? <PriceText text={text} cadence={cadence} /> : '—'}
      </span>
      <span className="truncate text-xs text-muted-foreground">{sub}</span>
    </span>
    {tag}
  </button>
)

const DiscountSection = ({
  value,
  invalid,
  note,
  onChange,
}: {
  value: string
  invalid: boolean
  /** Under "Discount": where it goes ("Saved as a custom price"). */
  note: string
  onChange: (value: string) => void
}) => {
  const id = useId()
  return (
    // One row, its label the section's: no heading over it.
    <SidePanelSection>
      <PanelRows>
        <PanelRow
          label="Discount"
          htmlFor={id}
          hint={invalid ? <span className="text-destructive">Above 0 and at most 100.</span> : note}
        >
          <FieldBox suffix="% off" invalid={invalid}>
            <input
              id={id}
              inputMode="decimal"
              value={value}
              placeholder="None"
              onChange={e => onChange(e.target.value.replace(/[^\d.]/g, ''))}
              aria-invalid={invalid}
              className={FIELD_INPUT}
            />
          </FieldBox>
        </PanelRow>
      </PanelRows>
    </SidePanelSection>
  )
}

/** What the deal holds of the line: its seats, its level of usage, its quantity. */
const QuantitySection = ({
  title,
  quantity,
  value,
  onChange,
  onLevel,
}: {
  title: string
  quantity: LineQuantity
  value: QuantityValue
  onChange: (value: QuantityValue) => void
  onLevel: (level: bigint) => void
}) => (
  <SidePanelSection title={title}>
    <PanelRows>
      {quantity.kind === 'level' && value.kind === 'level' ? (
        <LevelRow quantity={quantity} value={value.value} onLevel={onLevel} />
      ) : quantity.kind === 'seats' && value.kind === 'seats' ? (
        <CountRow
          label={quantity.unit}
          hint={
            quantity.min || quantity.max
              ? `Between ${quantity.min ?? 0} and ${quantity.max ?? 'any number'}`
              : 'How many it starts with'
          }
          value={value.value}
          min={quantity.min ?? 0}
          max={quantity.max}
          onChange={next => onChange({ kind: 'seats', value: next })}
        />
      ) : quantity.kind === 'count' && value.kind === 'count' ? (
        <CountRow
          label="Quantity"
          hint={quantity.max ? `At most ${quantity.max} on a subscription` : 'How many it holds'}
          value={value.value}
          min={1}
          max={quantity.max}
          onChange={next => onChange({ kind: 'count', value: next ?? 1 })}
        />
      ) : null}
    </PanelRows>
  </SidePanelSection>
)

/** The level of usage it commits to: field tabs, a menu past four levels. */
const LevelRow = ({
  quantity,
  value,
  onLevel,
}: {
  quantity: Extract<LineQuantity, { kind: 'level' }>
  value?: bigint
  onLevel: (level: bigint) => void
}) => {
  const id = useId()
  const menu = quantity.levels.length > 4
  const labels = Object.fromEntries(
    quantity.levels.map(level => [level.value.toString(), level.label])
  )
  return (
    <PanelRow
      label="Committed level"
      hint={value === undefined ? 'Choose the level it commits to' : 'The usage its fee includes'}
      htmlFor={menu ? id : undefined}
      wide={!menu}
    >
      {menu ? (
        <Select value={value?.toString() ?? ''} onValueChange={next => onLevel(BigInt(next))}>
          <SelectTrigger id={id} className={FIELD_SELECT}>
            <SelectValue placeholder="Choose a level">
              {value !== undefined ? labels[value.toString()] : undefined}
            </SelectValue>
          </SelectTrigger>
          <SelectContent>
            {quantity.levels.map(level => (
              <SelectItem key={level.value.toString()} value={level.value.toString()}>
                {level.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      ) : (
        <FieldChoice<string>
          label="Committed level"
          value={value?.toString()}
          choices={quantity.levels.map(level => ({
            value: level.value.toString(),
            disabled: false,
          }))}
          labels={labels}
          onChange={next => onLevel(BigInt(next))}
        />
      )}
    </PanelRow>
  )
}

/** A count with − and + beside it, as a settings row: what it is on the left. */
const CountRow = ({
  label,
  hint,
  value,
  min,
  max,
  onChange,
}: {
  label: string
  hint: string
  value?: number
  min: number
  max?: number
  onChange: (value: number | undefined) => void
}) => {
  const id = useId()
  const clamp = (n: number) => Math.max(min, max !== undefined ? Math.min(max, n) : n)
  // From none, either step starts at the least it may hold.
  const step = (by: number) => onChange(value === undefined ? Math.max(min, 1) : clamp(value + by))
  const stepper =
    'flex w-8 shrink-0 items-center justify-center text-muted-foreground transition-colors hover:bg-foreground/[0.05] hover:text-foreground disabled:opacity-40 disabled:hover:bg-transparent'
  return (
    <PanelRow label={label} hint={hint} htmlFor={id}>
      <div className={cn(FIELD_BOX, 'gap-0 overflow-hidden px-0')}>
        <button
          type="button"
          aria-label={`Fewer ${label.toLowerCase()}`}
          className={cn(stepper, 'h-full border-r-[0.5px] border-foreground/[0.1]')}
          disabled={value !== undefined && value <= min}
          onClick={() => step(-1)}
        >
          <Minus size={14} />
        </button>
        <input
          id={id}
          inputMode="numeric"
          value={value ?? ''}
          placeholder="—"
          onChange={e => {
            const digits = e.target.value.replace(/[^\d]/g, '')
            onChange(digits === '' ? undefined : clamp(parseInt(digits)))
          }}
          className={cn(FIELD_INPUT, 'text-center')}
        />
        <button
          type="button"
          aria-label={`More ${label.toLowerCase()}`}
          className={cn(stepper, 'h-full border-l-[0.5px] border-foreground/[0.1]')}
          disabled={max !== undefined && value !== undefined && value >= max}
          onClick={() => step(1)}
        >
          <Plus size={14} />
        </button>
      </div>
    </PanelRow>
  )
}
