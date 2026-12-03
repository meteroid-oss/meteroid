import {
  Badge,
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  cn,
} from '@md/ui'
import { Tag, X } from 'lucide-react'
import { useState } from 'react'

import { raisedList, raisedListRow } from '@/components/RaisedList'
import { RowActionButton } from '@/components/RowActionButton'
import {
  AddMenuButton,
  FrameEmpty,
  FrameFooter,
} from '@/features/customers/cards/ContainedTableSection'
import {
  billedWords,
  chipParts,
  countsWords,
  priceWords,
} from '@/features/plans/canvas/billingWords'
import { couponGivesLabel } from '@/features/productCatalog/coupons/discountLabel'
import { ProductIcon } from '@/features/productCatalog/items/ProductIcon'

import { addOnPriceIn } from './addOnPrice'

import type { ChargeContext } from '@/features/plans/canvas/billingWords'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { Coupon } from '@/rpc/api/coupons/v1/models_pb'
import type { ReactNode } from 'react'

/** An add-on's price in the subscription's currency, in the plan editor's words. */
const addOnWords = (addOn: AddOn, currency?: string) => {
  const price = addOnPriceIn(addOn, currency)
  if (!price) return undefined
  const ctx: ChargeContext = { product: { feeStructure: addOn.feeStructure } }
  return {
    what: [countsWords(price, ctx), billedWords(price, ctx)].filter(Boolean).join(' · '),
    amount: chipParts(priceWords(price, ctx)).strong,
  }
}

/** A contained empty state: a frame with a line of centred text in it, its add under it. */
const EmptyBox = ({ footer, children }: { footer?: ReactNode; children: ReactNode }) => (
  <div className="overflow-hidden rounded-lg border border-foreground/12 bg-contained">
    <FrameEmpty>{children}</FrameEmpty>
    {footer}
  </div>
)

/** The plan's add-ons not yet added, searchable: those without a price in the currency greyed. */
export const AddOnMenu = ({
  choices,
  currency,
  onPick,
}: {
  choices: AddOn[]
  currency?: string
  onPick: (addOnId: string) => void
}) => (
  <Command>
    <CommandInput placeholder="Search add-ons…" />
    <CommandList>
      <CommandEmpty>No add-on matches.</CommandEmpty>
      <AddOnGroup choices={choices} currency={currency} onPick={onPick} />
    </CommandList>
  </Command>
)

/** The add-ons as a group of a Command, e.g. above the products in the quote's add menu. */
export const AddOnGroup = ({
  choices,
  currency,
  onPick,
  search,
}: {
  choices: AddOn[]
  currency?: string
  onPick: (addOnId: string) => void
  /** Filtered here, for a Command that doesn't filter itself. */
  search?: string
}) => {
  const shown = search
    ? choices.filter(a => a.name.toLowerCase().includes(search.toLowerCase()))
    : choices
  if (!shown.length) return null
  return (
    <CommandGroup heading="Add-ons for this plan">
      {shown.map(addOn => {
        const words = addOnWords(addOn, currency)
        // Sold at its price in the currency only.
        const unpriced = !words && Boolean(currency)
        return (
          <CommandItem
            key={addOn.id}
            value={`addon ${addOn.name} ${addOn.id}`}
            disabled={unpriced}
            onSelect={() => onPick(addOn.id)}
          >
            <ProductIcon icon={addOn.productIcon} color={addOn.productColor} size="sm" />
            <span className="min-w-0 flex-1 truncate">{addOn.name}</span>
            <span className="shrink-0 text-xs tabular-nums text-muted-foreground">
              {words ? words.amount : `No price in ${currency}`}
            </span>
          </CommandItem>
        )
      })}
    </CommandGroup>
  )
}

interface CouponsListProps {
  selectedCoupons: { couponId: string }[]
  onCouponAdd: (couponId: string) => void
  onCouponRemove: (couponId: string) => void
  availableCoupons: Coupon[]
  isCouponAvailable?: (coupon: Coupon) => boolean
  /** What the coupons apply to, in the empty state. */
  subject?: string
}

/**
 * The coupons applied to the subscription: a raised list, each its code, what it gives and a
 * remove; added from the app's searchable add menu under them.
 */
export const CouponsList = ({
  selectedCoupons,
  onCouponAdd,
  onCouponRemove,
  availableCoupons,
  isCouponAvailable,
  subject = 'subscription',
}: CouponsListProps) => {
  const [adding, setAdding] = useState(false)

  const couponRows = selectedCoupons.flatMap(entry => {
    const coupon = availableCoupons.find(c => c.id === entry.couponId)
    return coupon ? [coupon] : []
  })
  const couponChoices = availableCoupons.filter(
    c => !selectedCoupons.some(s => s.couponId === c.id)
  )

  const add = (
    <FrameFooter>
      <AddMenuButton
        label="Add a coupon"
        open={adding}
        onOpenChange={setAdding}
        disabled={!couponChoices.length}
      >
        <CouponMenu
          choices={couponChoices}
          isCouponAvailable={isCouponAvailable}
          onPick={id => {
            setAdding(false)
            onCouponAdd(id)
          }}
        />
      </AddMenuButton>
    </FrameFooter>
  )

  if (!couponRows.length) {
    return (
      <EmptyBox footer={add}>
        {availableCoupons.length
          ? `No coupons on this ${subject} yet.`
          : 'There are no active coupons.'}
      </EmptyBox>
    )
  }

  return (
    <>
      <div
        className={cn(
          raisedList,
          'border-foreground/12 divide-foreground/12 [&>[data-frame-footer]]:border-t-0'
        )}
      >
        {couponRows.map(coupon => {
          const available = isCouponAvailable ? isCouponAvailable(coupon) : true
          return (
            <div
              key={coupon.id}
              className={cn(raisedListRow, 'flex items-center gap-3', !available && 'bg-warning/5')}
            >
              {/* In its tile, as a product's icon: neutral, lighter than the row. */}
              <span
                aria-hidden
                className="inline-flex size-7 shrink-0 items-center justify-center rounded-md border border-border bg-foreground/[0.04] text-muted-foreground"
              >
                <Tag size={14} />
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex min-w-0 items-center gap-2">
                  <span className="truncate text-sm font-medium text-foreground">
                    {coupon.code}
                  </span>
                  {!available && (
                    <Badge variant="secondary" size="sm" className="shrink-0 font-normal">
                      Not for this plan
                    </Badge>
                  )}
                </div>
                {coupon.description && (
                  <p className="truncate text-xs text-muted-foreground" title={coupon.description}>
                    {coupon.description}
                  </p>
                )}
              </div>
              <span className="shrink-0 text-sm font-medium text-foreground">
                {couponGivesLabel(coupon)}
              </span>
              <Tooltip>
                <TooltipTrigger asChild>
                  <RowActionButton
                    aria-label={`Remove ${coupon.code}`}
                    onClick={() => onCouponRemove(coupon.id)}
                  >
                    <X />
                  </RowActionButton>
                </TooltipTrigger>
                <TooltipContent>Remove coupon</TooltipContent>
              </Tooltip>
            </div>
          )
        })}
        {add}
      </div>
    </>
  )
}

/** The active coupons not yet added, searchable: those not for this plan greyed. */
export const CouponMenu = ({
  choices,
  isCouponAvailable,
  onPick,
}: {
  choices: Coupon[]
  isCouponAvailable?: (coupon: Coupon) => boolean
  onPick: (couponId: string) => void
}) => (
  <Command>
    <CommandInput placeholder="Search coupons…" />
    <CommandList>
      <CommandEmpty>No coupon matches.</CommandEmpty>
      <CommandGroup heading="Active coupons">
        {choices.map(coupon => {
          const available = isCouponAvailable ? isCouponAvailable(coupon) : true
          return (
            <CommandItem
              key={coupon.id}
              value={`${coupon.code} ${coupon.description} ${coupon.id}`}
              disabled={!available}
              onSelect={() => onPick(coupon.id)}
            >
              <Tag className="text-muted-foreground" />
              <span className="min-w-0 flex-1 truncate">{coupon.code}</span>
              <span className="shrink-0 text-xs text-muted-foreground">
                {available ? couponGivesLabel(coupon) : 'Not for this plan'}
              </span>
            </CommandItem>
          )
        })}
      </CommandGroup>
    </CommandList>
  </Command>
)
