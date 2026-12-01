import {
  Button,
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuTrigger,
  Skeleton,
} from '@md/ui'
import { SlidersHorizontal, Tag } from 'lucide-react'
import { useState } from 'react'

import { CouponMenu } from '@/features/addons/AddOnCouponSelector'
import { AddMenuButton, FrameFooter } from '@/features/customers/cards/ContainedTableSection'
import { priceSummaryBadges } from '@/features/plans/pricecomponents/utils'
import { useCreditUnits } from '@/features/pricing/CreditUnitPriceFields'
import { protoFeeTypeToComponentFeeType } from '@/features/pricing/formData'
import { couponGivesLabel } from '@/features/productCatalog/coupons/discountLabel'
import { DealSummary } from '@/features/quotes/editor/DealSummary'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import { LinesTable } from '@/features/quotes/editor/LinesTable'
import { discountedLines } from '@/features/quotes/editor/quotePreview'
import { useEditorTotals } from '@/features/quotes/editor/useQuoteTotals'
import { PlanLockChip } from '@/features/settings/components/PlanLockChip'
import {
  ChargeSheet,
  FeeForm,
  FeeProductMenu,
  PlanChargePriceForm,
  feeFromProduct,
  salesCadence,
  usePlanVersionFamily,
} from '@/features/subscriptions/pricecomponents/ChargeDialogs'
import {
  planComponentDisplayPrice,
  pricingTransitions,
} from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'

import type { LinesTableActions } from '@/features/quotes/editor/LinesTable'
import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { EditorLine, QuoteV2State } from '@/features/quotes/editor/quoteV2'
import type { PriceComponentsState } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import type { GateState } from '@/hooks/useEntitlement'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { Coupon } from '@/rpc/api/coupons/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { ProductWithPrice } from '@/rpc/api/products/v1/models_pb'
import type { CreateQuote } from '@/rpc/api/quotes/v1/models_pb'
import type { Dispatch, ReactNode, SetStateAction } from 'react'

type AddOnSelection = { addOnId: string; quantity?: number }
type CouponSelection = { couponId: string }

interface LinesSectionProps {
  customerId?: string
  planVersionId?: string
  currency?: string
  /** The plan's charges as bought in `planOption`. */
  planComponents?: PriceComponent[]
  pricing: PriceComponentsState
  setPricing: Dispatch<SetStateAction<PriceComponentsState>>
  pricingErrors: string[]
  lines: EditorLine[]
  addOns: AddOnSelection[]
  setAddOns: Dispatch<SetStateAction<AddOnSelection[]>>
  availableAddOns: AddOn[]
  coupons: CouponSelection[]
  setCoupons: Dispatch<SetStateAction<CouponSelection[]>>
  availableCoupons: Coupon[]
  exampleAmountByKey: Map<string, string | undefined>
  v2: QuoteV2State
  setV2: Dispatch<SetStateAction<QuoteV2State>>
  lineEditing: GateState
  /** The quote's minimum commitment, when the edition offers it. */
  minimumCommitment?: ReactNode
  /** A quote prices for a customer; a template does not. */
  requireCustomer?: boolean
  /** The totals request: the estimate under the lines, and the discounted lines' amounts. */
  buildTotalsRequest?: (values: Partial<QuoteFormValues>) => CreateQuote | undefined
  /** Why the totals can't be requested yet, in words for the user. */
  totalsBlockedReason?: string
  totalsLoading?: boolean
  quoteId?: string
}

const noRequest = () => undefined

export const LinesSection = ({
  customerId,
  planVersionId,
  currency,
  planComponents,
  pricing,
  setPricing,
  pricingErrors,
  lines,
  addOns,
  setAddOns,
  availableAddOns,
  coupons,
  setCoupons,
  availableCoupons,
  exampleAmountByKey,
  v2,
  setV2,
  lineEditing,
  minimumCommitment,
  requireCustomer = true,
  buildTotalsRequest,
  totalsBlockedReason,
  totalsLoading = false,
  quoteId,
}: LinesSectionProps) => {
  const totals = useEditorTotals(
    buildTotalsRequest ?? noRequest,
    !buildTotalsRequest || Boolean(totalsBlockedReason) || totalsLoading,
    quoteId
  )
  const [editing, setEditing] = useState<Editing>()
  const familyLocalId = usePlanVersionFamily(planVersionId)
  const close = () => setEditing(undefined)

  const actions: LinesTableActions = {
    toggleRemoval: id => setPricing(prev => pricingTransitions.toggleRemoval(prev, id)),
    updateConfiguration: (id, config) =>
      setPricing(prev => pricingTransitions.updateConfiguration(prev, id, config)),
    startOverride: componentId => setEditing({ what: 'price', componentId }),
    removeOverride: id => setPricing(prev => pricingTransitions.removeOverride(prev, id)),
    editExtra: index => setEditing({ what: 'fee', index }),
    removeExtra: index => setPricing(prev => pricingTransitions.removeExtra(prev, index)),
    setExampleQuantity: (key, quantity) =>
      setPricing(prev => pricingTransitions.setExampleQuantity(prev, key, quantity)),
    setAddOnQuantity: (id, quantity) =>
      setAddOns(prev => prev.map(a => (a.addOnId === id ? { ...a, quantity } : a))),
    removeAddOn: id => setAddOns(prev => prev.filter(a => a.addOnId !== id)),
  }

  const setDisplay = (patch: Partial<QuoteV2State['displayOptions']>) =>
    setV2(prev => ({ ...prev, displayOptions: { ...prev.displayOptions, ...patch } }))

  const ready = Boolean(
    planVersionId && (!requireCustomer || customerId) && currency && planComponents
  )

  const content = () => {
    if (!planVersionId) {
      return (
        <p className="rounded-lg border border-foreground/12 bg-card px-4 py-6 text-center text-[13px] text-muted-foreground">
          Choose a plan under Quote details: its charges appear here.
        </p>
      )
    }
    if (requireCustomer && !customerId) {
      return (
        <p className="rounded-lg border border-foreground/12 bg-card px-4 py-6 text-center text-[13px] text-muted-foreground">
          Choose the customer: the lines are priced for them.
        </p>
      )
    }
    if (!currency || !planComponents) {
      return (
        <div className="flex flex-col gap-2">
          <Skeleton height={36} />
          <Skeleton height={36} />
          <Skeleton height={36} />
        </div>
      )
    }

    const cadence = salesCadence(planComponents)
    const editingComponent =
      editing?.what === 'price' ? planComponents.find(c => c.id === editing.componentId) : undefined
    const editingFee = editing?.what === 'fee' ? pricing.components.extra[editing.index] : undefined
    const unpickedAddOns = availableAddOns.filter(a => !addOns.some(s => s.addOnId === a.id))
    const unpickedCoupons = availableCoupons.filter(c => !coupons.some(s => s.couponId === c.id))

    const bands = (
      <>
        {minimumCommitment && (
          <div className="border-t border-foreground/12 px-4 py-3">{minimumCommitment}</div>
        )}

        {/* The table's own footer: what can be added to the lines, as the rows they become. */}
        <FrameFooter>
          <AddFeeMenu
            currency={currency}
            familyLocalId={familyLocalId}
            onPick={product => {
              const fee = feeFromProduct(product, cadence)
              if (fee) setPricing(prev => pricingTransitions.addExtra(prev, fee))
              else setEditing({ what: 'newFee', product })
            }}
            onNew={name => setEditing({ what: 'newFee', name })}
          />
          <AddOnPicker
            currency={currency}
            available={unpickedAddOns}
            onPick={id => setAddOns(prev => [...prev, { addOnId: id, quantity: 1 }])}
          />
          <CouponPicker
            available={unpickedCoupons}
            onPick={id => setCoupons(prev => [...prev, { couponId: id }])}
          />
        </FrameFooter>
      </>
    )

    return (
      <>
        <LinesTable
          currency={currency}
          planComponents={planComponents}
          pricing={pricing}
          lines={lines}
          addOns={addOns}
          availableAddOns={availableAddOns}
          exampleAmountByKey={exampleAmountByKey}
          v2={v2}
          setV2={setV2}
          lineEditing={lineEditing === 'open'}
          discounted={discountedLines(totals.pricedLines)}
          actions={actions}
          // Coupons as rows after the lines, in the table's own columns.
          discounts={coupons.map(({ couponId }) => {
            const coupon = availableCoupons.find(c => c.id === couponId)
            return {
              key: couponId,
              icon: <Tag />,
              name: coupon?.code ?? 'Coupon',
              gives: coupon ? couponGivesLabel(coupon) : undefined,
              onRemove: () => setCoupons(prev => prev.filter(c => c.couponId !== couponId)),
            }
          })}
          bands={bands}
        />

        {pricingErrors.length > 0 && (
          <ul className="-mt-2 flex flex-col gap-0.5 text-[13px] text-warning">
            {pricingErrors.map(error => (
              <li key={error}>{error}</li>
            ))}
          </ul>
        )}

        {buildTotalsRequest && (
          <DealSummary
            totals={totals.totals}
            isLoading={totals.isLoading}
            isUpdating={totals.isUpdating}
            isError={totals.isError}
            error={totals.error}
            pendingReason={
              totalsBlockedReason ?? (totalsLoading || totals.request ? undefined : 'Unavailable')
            }
          />
        )}

        {/* A price or a fee opens in the slide-out, as on a new subscription: the table stays put. */}
        {editingComponent && (
          <ChargeSheet
            title={
              pricing.components.overridden.some(o => o.componentId === editingComponent.id)
                ? 'Edit the custom price'
                : 'Set a custom price'
            }
            description={`What ${editingComponent.name} costs on this quote, in place of the plan's price.`}
            onClose={close}
          >
            <PlanChargePriceForm
              component={editingComponent}
              price={planComponentDisplayPrice(
                editingComponent,
                pricing.components.parameterized.find(p => p.componentId === editingComponent.id),
                undefined,
                currency
              )}
              override={pricing.components.overridden.find(
                o => o.componentId === editingComponent.id
              )}
              currency={currency}
              onClose={close}
              onSave={override => {
                setPricing(prev =>
                  pricingTransitions.addOverride(prev, editingComponent.id, override)
                )
                close()
              }}
            />
          </ChargeSheet>
        )}
        {editing?.what === 'fee' && editingFee && (
          <ChargeSheet
            title="Edit the fee"
            description="A charge on top of the plan, billed with the subscription."
            onClose={close}
          >
            <FeeForm
              fee={editingFee}
              // An extra line is known by its name (its order, description and discount).
              renamable={false}
              currency={currency}
              cadence={cadence}
              familyLocalId={familyLocalId}
              onClose={close}
              onSave={fee => {
                const index = editing.index
                setPricing(prev => pricingTransitions.updateExtra(prev, index, fee))
                close()
              }}
            />
          </ChargeSheet>
        )}
        {editing?.what === 'newFee' && (
          <ChargeSheet
            title="Add a fee"
            description="A charge on top of the plan, billed with the subscription."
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
                setPricing(prev => pricingTransitions.addExtra(prev, fee))
                close()
              }}
            />
          </ChargeSheet>
        )}
      </>
    )
  }

  return (
    <>
      <EditorSection
        id="quote-lines"
        title="Line items"
        aside={
          ready && lineEditing !== 'hidden' ? (
            <DisplayMenu
              disabled={lineEditing !== 'open'}
              showListPrice={v2.displayOptions.showListPrice}
              hideZeroLines={v2.displayOptions.hideZeroLines}
              onChange={setDisplay}
            />
          ) : undefined
        }
      >
        {content()}
      </EditorSection>
    </>
  )
}

type Editing =
  | { what: 'price'; componentId: string }
  | { what: 'fee'; index: number }
  | { what: 'newFee'; product?: ProductWithPrice; name?: string }

/** How the lines read on the document: in the section's header, out of the table's way. */
const DisplayMenu = ({
  disabled,
  showListPrice,
  hideZeroLines,
  onChange,
}: {
  disabled: boolean
  showListPrice: boolean
  hideZeroLines: boolean
  onChange: (patch: Partial<QuoteV2State['displayOptions']>) => void
}) => (
  <div className="flex items-center gap-2">
    {disabled && <PlanLockChip />}
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button type="button" variant="ghost" size="sm" hasIcon disabled={disabled}>
          <SlidersHorizontal className="h-3.5 w-3.5" />
          Display
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-56">
        <DropdownMenuLabel className="text-xs font-normal text-muted-foreground">
          On the quote document
        </DropdownMenuLabel>
        <DropdownMenuCheckboxItem
          checked={showListPrice}
          onCheckedChange={checked => onChange({ showListPrice: checked })}
          onSelect={e => e.preventDefault()}
        >
          Show list price
        </DropdownMenuCheckboxItem>
        <DropdownMenuCheckboxItem
          checked={hideZeroLines}
          onCheckedChange={checked => onChange({ hideZeroLines: checked })}
          onSelect={e => e.preventDefault()}
        >
          Hide free lines
        </DropdownMenuCheckboxItem>
      </DropdownMenuContent>
    </DropdownMenu>
  </div>
)

/** Add a fee: one of the family's products goes straight in; a new charge opens in the slide-out. */
const AddFeeMenu = ({
  currency,
  familyLocalId,
  onPick,
  onNew,
}: {
  currency: string
  familyLocalId?: string
  onPick: (product: ProductWithPrice) => void
  onNew: (name?: string) => void
}) => {
  const [open, setOpen] = useState(false)
  return (
    <AddMenuButton label="Add a fee" open={open} onOpenChange={setOpen}>
      <FeeProductMenu
        currency={currency}
        familyLocalId={familyLocalId}
        onPick={product => {
          setOpen(false)
          onPick(product)
        }}
        onNew={name => {
          setOpen(false)
          onNew(name)
        }}
      />
    </AddMenuButton>
  )
}

const AddOnPicker = ({
  currency,
  available,
  onPick,
}: {
  currency: string
  available: AddOn[]
  onPick: (addOnId: string) => void
}) => {
  const [open, setOpen] = useState(false)
  const creditUnits = useCreditUnits()

  return (
    <AddMenuButton
      label="Add an add-on"
      open={open}
      onOpenChange={setOpen}
      disabled={available.length === 0}
      title={available.length === 0 ? 'No other add-on is sold with this plan' : undefined}
    >
      <Command>
        <CommandInput placeholder="Search add-ons" />
        <CommandList>
          <CommandEmpty>No matching add-on</CommandEmpty>
          <CommandGroup>
            {available.map(addOn => (
              <CommandItem
                key={addOn.id}
                value={`${addOn.name} ${addOn.id}`}
                onSelect={() => {
                  onPick(addOn.id)
                  setOpen(false)
                }}
                className="flex items-center justify-between gap-3"
              >
                <span className="truncate">{addOn.name}</span>
                <span className="shrink-0 text-xs text-muted-foreground">
                  {priceSummaryBadges(
                    protoFeeTypeToComponentFeeType(addOn.feeType),
                    addOn.price,
                    currency,
                    creditUnits
                  ).join(' / ')}
                </span>
              </CommandItem>
            ))}
          </CommandGroup>
        </CommandList>
      </Command>
    </AddMenuButton>
  )
}

const CouponPicker = ({
  available,
  onPick,
}: {
  available: Coupon[]
  onPick: (couponId: string) => void
}) => {
  const [open, setOpen] = useState(false)
  return (
    <AddMenuButton
      label="Add a coupon"
      open={open}
      onOpenChange={setOpen}
      disabled={available.length === 0}
      title={available.length === 0 ? 'No other coupon applies to this plan' : undefined}
    >
      <CouponMenu
        choices={available}
        onPick={id => {
          setOpen(false)
          onPick(id)
        }}
      />
    </AddMenuButton>
  )
}
