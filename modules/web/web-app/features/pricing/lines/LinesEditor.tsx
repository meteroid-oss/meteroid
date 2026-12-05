import { skipToken } from '@connectrpc/connect-query'
import { Button, CommandGroup, CommandItem, cn } from '@md/ui'
import { Plus, Undo2 } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'

import { AddOnMenu } from '@/features/addons/AddOnCouponSelector'
import { AddMenuButton } from '@/features/customers/cards/ContainedTableSection'
import { DiscountMenu } from '@/features/pricing/lines/DiscountMenu'
import { Island, IslandFoot, Labelled } from '@/features/pricing/lines/Island'
import { LinePricePanel } from '@/features/pricing/lines/LinePricePanel'
import { LinesTable } from '@/features/pricing/lines/LinesTable'
import { ADD_BUTTON, CONTAINER, QUIET_BUTTON } from '@/features/pricing/lines/editorStyles'
import {
  FeePanel,
  FeeProductMenu,
  salesCadence,
  usePlanVersionFamily,
} from '@/features/subscriptions/pricecomponents/ChargeDialogs'
import { pricingTransitions } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import { useQuery } from '@/lib/connectrpc'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'

import type { StartTargets } from '@/edition/types'
import type { DiscountChoices } from '@/features/pricing/lines/DiscountMenu'
import type {
  LineDetails,
  LineTarget,
  LinesTableActions,
} from '@/features/pricing/lines/LinesTable'
import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { EditorLine } from '@/features/quotes/editor/quoteV2'
import type { PriceComponentsState } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { ProductWithPrice } from '@/rpc/api/products/v1/models_pb'
import type { Dispatch, ReactNode, SetStateAction } from 'react'

// The add buttons at the lines' foot: 28px, a hairline edge and a 1px drop.
const ADD_TRIGGER = cn('h-7 pl-1.5 pr-2.5', ADD_BUTTON)

interface LinesEditorProps {
  /** What the lines are priced on, in the sheets' words: a later phase is one of its own. */
  subject: 'quote' | 'subscription' | 'phase'
  planVersionId: string
  currency: string
  /** The plan's charges as bought in its option. */
  planComponents: PriceComponent[]
  pricing: PriceComponentsState
  setPricing: Dispatch<SetStateAction<PriceComponentsState>>
  /** Kept for the callers; a line missing its configuration shows it in its own row. */
  pricingErrors?: string[]
  lines: EditorLine[]
  addOns: AddOnSelection[]
  setAddOns: Dispatch<SetStateAction<AddOnSelection[]>>
  availableAddOns: AddOn[]
  exampleAmountByKey?: Map<string, string | undefined>
  details?: LineDetails
  /**
   * The minimum commitment, when the edition offers it: its row under the discounts, its add (in
   * the phase's foot) put in the place given.
   */
  minimumCommitment?: (addTarget: HTMLElement | null) => ReactNode
  /** The first phase's discounts: their rows (an offer, coupons), and what can be added. */
  discounts?: { rows: ReactNode; choices: DiscountChoices }
  /** Features granted on top of the plan: their rows, their add put in the place given. */
  features?: (addTarget: HTMLElement | null) => ReactNode
  /**
   * Places in the phase a module fills (its title and length, the discount from the start): its
   * top, a discount row, the foot's end.
   */
  onTargets?: (targets: StartTargets) => void
  /** Above the phase: the free trial before it. */
  trial?: ReactNode
  /** Seats a later phase bills at least (by plan component). */
  seatFloors?: string[]
  /** Fees of the start a later phase leaves out: rows to bring them back. */
  leftOutExtras?: { name: string; onUndo: () => void }[]
  /** Only prices, seats and add-ons change (a phase switching plan): no line left out or added. */
  onlyPrices?: boolean
}

type Editing =
  | { what: 'line'; target: LineTarget }
  | { what: 'newFee'; product?: ProductWithPrice; name?: string }

/**
 * A phase of a quote or a new subscription, the first or a later one, in its container: its title and length (a
 * module's), the lines it bills as an island of rows (the plan's charges, the fees added, the
 * add-ons), its discounts, minimum and features, and in its foot what can still be added. A price
 * opens in the slide-out.
 */
export const LinesEditor = ({
  subject,
  planVersionId,
  currency,
  planComponents,
  pricing,
  setPricing,
  lines,
  addOns,
  setAddOns,
  availableAddOns,
  exampleAmountByKey,
  details,
  minimumCommitment,
  discounts,
  features,
  onTargets,
  trial,
  seatFloors,
  leftOutExtras,
  onlyPrices = false,
}: LinesEditorProps) => {
  const [top, setTop] = useState<HTMLDivElement | null>(null)
  const [band, setBand] = useState<HTMLDivElement | null>(null)
  const [footer, setFooter] = useState<HTMLDivElement | null>(null)
  const [minimumAdd, setMinimumAdd] = useState<HTMLDivElement | null>(null)
  const [featuresAdd, setFeaturesAdd] = useState<HTMLDivElement | null>(null)
  // The module's discount on the invoice, when it offers one: kept as a function, not an updater.
  const [invoiceDiscount, setInvoiceDiscountState] = useState<{ open: () => void }>()
  const setInvoiceDiscount = useCallback(
    (open: (() => void) | undefined) => setInvoiceDiscountState(open ? { open } : undefined),
    []
  )
  // Told once each place mounts; the caller's setter is stable.
  useEffect(() => {
    onTargets?.({ header: top, band, footer, setInvoiceDiscount })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [top, band, footer])
  const [editing, setEditing] = useState<Editing>()
  const [adding, setAdding] = useState<'product' | 'addOn' | false>(false)
  const familyLocalId = usePlanVersionFamily(planVersionId)
  const planName = useQuery(
    getPlanWithVersionByVersionId,
    planVersionId ? { localId: planVersionId } : skipToken
  ).data?.plan?.plan?.name
  const close = () => setEditing(undefined)
  const cadence = salesCadence(planComponents)

  const actions: LinesTableActions = {
    toggleRemoval: id => setPricing(prev => pricingTransitions.toggleRemoval(prev, id)),
    configure: target => setEditing({ what: 'line', target }),
    removeExtra: index => setPricing(prev => pricingTransitions.removeExtra(prev, index)),
    setExampleQuantity: (key, quantity) =>
      setPricing(prev => pricingTransitions.setExampleQuantity(prev, key, quantity)),
    removeAddOn: id => setAddOns(prev => prev.filter(a => a.addOnId !== id)),
  }

  const unpickedAddOns = availableAddOns.filter(a => !addOns.some(s => s.addOnId === a.id))
  const excluded = planComponents.filter(c => pricing.components.removed.includes(c.id))

  const pick = (then: () => void) => {
    setAdding(false)
    then()
  }

  const foot = (
    // Two adds: a product (or a plan charge left out, back in), and an add-on.
    <IslandFoot>
      {!onlyPrices && (
      <AddMenuButton
        label="Add product"
        open={adding === 'product'}
        onOpenChange={open => setAdding(open ? 'product' : false)}
        className={ADD_TRIGGER}
      >
        <FeeProductMenu
          currency={currency}
          familyLocalId={familyLocalId}
          leading={search => (
            <ExcludedGroup
              components={excluded}
              search={search}
              onPick={id =>
                pick(() => setPricing(prev => pricingTransitions.toggleRemoval(prev, id)))
              }
            />
          )}
          // A product of the catalog opens on its prices: one is picked, or a new one priced.
          onPick={product => pick(() => setEditing({ what: 'newFee', product }))}
          onNew={name => pick(() => setEditing({ what: 'newFee', name }))}
        />
      </AddMenuButton>
      )}
      {unpickedAddOns.length > 0 && (
        <AddMenuButton
          label="Add add-on"
          open={adding === 'addOn'}
          onOpenChange={open => setAdding(open ? 'addOn' : false)}
          className={ADD_TRIGGER}
        >
          <AddOnMenu
            choices={unpickedAddOns}
            currency={currency}
            onPick={id => pick(() => setAddOns(prev => [...prev, { addOnId: id, quantity: 1 }]))}
          />
        </AddMenuButton>
      )}
    </IslandFoot>
  )

  const discountMenu = (trigger: ReactNode, align?: 'start' | 'end') =>
    discounts && (
      <DiscountMenu
        trigger={trigger}
        align={align}
        choices={discounts.choices}
        onInvoiceDiscount={invoiceDiscount?.open}
      />
    )

  return (
    <>
      {trial}
      <div className={cn(CONTAINER, 'group/phase flex flex-col gap-3 p-4')}>
        {/* The module's: the phase's title and how long it lasts. */}
        <div ref={setTop} className="flex flex-col gap-3 empty:hidden" />
        <Labelled label="Pricing">
          <LinesTable
            currency={currency}
            planComponents={planComponents}
            pricing={pricing}
            lines={lines}
            addOns={addOns}
            availableAddOns={availableAddOns}
            exampleAmountByKey={exampleAmountByKey}
            details={details}
            subject={subject}
            cadence={cadence}
            actions={actions}
            seatFloors={seatFloors}
            leftOutExtras={leftOutExtras}
            onlyPrices={onlyPrices}
            foot={foot}
          />
        </Labelled>

        {/* The discounts, an island of their own once there is one: its rows here and the
            module's, and what adds another. */}
        <Island className="hidden has-[[data-discount-row]]:block">
          {discounts?.rows}
          <div ref={setBand} className="contents" />
          {discounts && (
            <IslandFoot>
              {discountMenu(
                <Button type="button" variant="secondary" size="sm" hasIcon className={ADD_TRIGGER}>
                  <Plus size={14} />
                  Add discount
                </Button>
              )}
            </IslandFoot>
          )}
        </Island>

        {minimumCommitment?.(minimumAdd)}
        {features?.(featuresAdd)}

        {/* What the phase can still add, each as a quiet button: gone once it is there. */}
        <div className="-mb-1.5 -ml-2 -mt-1 flex flex-wrap gap-0.5 empty:hidden [&>div:empty]:hidden">
          {discounts &&
            discountMenu(
              <Button
                type="button"
                variant="ghost"
                size="sm"
                hasIcon
                className={cn(QUIET_BUTTON, 'group-has-[[data-discount-row]]/phase:hidden')}
              >
                <Plus size={14} />
                Discount
              </Button>
            )}
          <div ref={setMinimumAdd} className="contents" />
          <div ref={setFeaturesAdd} className="contents" />
          <div ref={setFooter} className="contents" />
        </div>
      </div>

      {/* A line, a product or a new charge opens in the "Configure price" panel. */}
      {editing?.what === 'line' && (
        <LinePricePanel
          target={editing.target}
          subject={subject}
          planName={planName && `${planName} plan`}
          currency={currency}
          cadence={cadence}
          planComponents={planComponents}
          pricing={pricing}
          setPricing={setPricing}
          addOns={addOns}
          setAddOns={setAddOns}
          availableAddOns={availableAddOns}
          details={details}
          familyLocalId={familyLocalId}
          onClose={close}
        />
      )}
      {editing?.what === 'newFee' && (
        <FeePanel
          subject={subject}
          currency={currency}
          cadence={cadence}
          familyLocalId={familyLocalId}
          startProduct={editing.product}
          startName={editing.name}
          onClose={close}
          onSave={fee => setPricing(prev => pricingTransitions.addExtra(prev, fee))}
        />
      )}
    </>
  )
}

/** The plan's charges left out, first in the add menu: picking one brings it back. */
const ExcludedGroup = ({
  components,
  search,
  onPick,
}: {
  components: PriceComponent[]
  search: string
  onPick: (componentId: string) => void
}) => {
  const shown = search
    ? components.filter(c => c.name.toLowerCase().includes(search.toLowerCase()))
    : components
  if (!shown.length) return null
  return (
    <CommandGroup heading="From the plan">
      {shown.map(component => (
        <CommandItem
          key={component.id}
          value={`excluded ${component.id}`}
          onSelect={() => onPick(component.id)}
        >
          <Undo2 className="text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">{component.name}</span>
          <span className="shrink-0 text-xs text-muted-foreground">Excluded</span>
        </CommandItem>
      ))}
    </CommandGroup>
  )
}
