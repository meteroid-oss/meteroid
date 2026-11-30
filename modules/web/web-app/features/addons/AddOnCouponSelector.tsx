import {
  Badge,
  Button,
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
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
import { Minus, MoreHorizontalIcon, Plus, Tag, X } from 'lucide-react'
import { useState } from 'react'

import { raisedList, raisedListRow } from '@/components/RaisedList'
import { RowActionButton } from '@/components/RowActionButton'
import {
  AddMenuButton,
  FrameEmpty,
  FrameFooter,
  framedTable,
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

interface AddOnsTableProps {
  selectedAddOns: { addOnId: string; quantity?: number }[]
  onAddOnAdd: (addOnId: string) => void
  onAddOnRemove: (addOnId: string) => void
  onAddOnQuantityChange?: (addOnId: string, quantity: number) => void
  availableAddOns: AddOn[]
  currency?: string
  /** What the add-ons are added to, in the empty state. */
  subject?: string
}

// Line · Quantity · Price · Amount · actions: the pricing table's columns, so the two line up.

const NONE = <span className="text-muted-foreground">—</span>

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

/**
 * The add-ons picked for the subscription, in a contained table with the pricing's columns; added
 * from the app's searchable add menu under the rows.
 */
export const AddOnsTable = ({
  selectedAddOns,
  onAddOnAdd,
  onAddOnRemove,
  onAddOnQuantityChange,
  availableAddOns,
  currency,
  subject = 'subscription',
}: AddOnsTableProps) => {
  const [adding, setAdding] = useState(false)

  const addOnRows = selectedAddOns.flatMap(entry => {
    const addOn = availableAddOns.find(a => a.id === entry.addOnId)
    return addOn ? [{ addOn, quantity: entry.quantity ?? 1 }] : []
  })
  const addOnChoices = availableAddOns.filter(a => !selectedAddOns.some(s => s.addOnId === a.id))

  const add = (
    <FrameFooter>
      <AddMenuButton
        label="Add an add-on"
        open={adding}
        onOpenChange={setAdding}
        disabled={!addOnChoices.length}
      >
        <AddOnMenu
          choices={addOnChoices}
          currency={currency}
          onPick={id => {
            setAdding(false)
            onAddOnAdd(id)
          }}
        />
      </AddMenuButton>
    </FrameFooter>
  )

  if (!addOnRows.length) {
    return (
      <EmptyBox footer={add}>
        {availableAddOns.length
          ? `No add-ons on this ${subject} yet.`
          : 'This plan has no add-ons.'}
      </EmptyBox>
    )
  }

  return (
    <>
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
            {addOnRows.map(({ addOn, quantity }) => {
              const words = addOnWords(addOn, currency)
              // Several of it when it allows more than one (none set: any number).
              const maxInstances = addOn.maxInstancesPerSubscription ?? null
              const supportsMultiple = maxInstances === null || maxInstances > 1
              return (
                <LineRow
                  key={addOn.id}
                  name={addOn.name}
                  badge="Add-on"
                  description={words?.what ?? `No price in ${currency}`}
                  warn={!words && Boolean(currency)}
                  quantity={
                    supportsMultiple && onAddOnQuantityChange ? (
                      <Stepper
                        name={addOn.name}
                        value={quantity}
                        max={maxInstances}
                        onChange={qty => onAddOnQuantityChange(addOn.id, qty)}
                      />
                    ) : (
                      <span className="tabular-nums">{quantity}</span>
                    )
                  }
                  price={
                    words ? (
                      <span
                        className="truncate whitespace-nowrap tabular-nums"
                        title={words.amount}
                      >
                        {words.amount}
                      </span>
                    ) : (
                      NONE
                    )
                  }
                  // A quantity above one reads as "3 × €10", as the quote editor shows it.
                  amount={
                    !words ? (
                      NONE
                    ) : quantity > 1 ? (
                      <span className="text-muted-foreground">
                        {quantity} × {words.amount}
                      </span>
                    ) : (
                      <span className="font-medium text-foreground">{words.amount}</span>
                    )
                  }
                  removeLabel="Remove add-on"
                  onRemove={() => onAddOnRemove(addOn.id)}
                />
              )
            })}
          </TableBody>
        </Table>
        {add}
      </div>
    </>
  )
}

/** A contained empty state: a frame with a line of centred text in it, its add under it. */
const EmptyBox = ({ footer, children }: { footer?: ReactNode; children: ReactNode }) => (
  <div className="overflow-hidden rounded-lg border border-foreground/12 bg-card">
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

// Every cell's first line is this tall, so text and inputs share a baseline across the row.
const FirstLine = ({ className, children }: { className?: string; children: ReactNode }) => (
  <div className={cn('flex min-h-7 items-center', className)}>{children}</div>
)

/** The pricing table's row: the name and a badge, what it is under it; its figures; its menu. */
const LineRow = ({
  name,
  badge,
  description,
  warn,
  quantity,
  price,
  amount,
  removeLabel,
  onRemove,
}: {
  name: string
  badge: string
  description: string
  /** Can't be billed as it is, e.g. no price in the currency or not for this plan. */
  warn?: boolean
  quantity: ReactNode
  price: ReactNode
  amount: ReactNode
  removeLabel: string
  onRemove: () => void
}) => (
  <TableRow className={cn('group', warn && 'bg-warning/5')}>
    <TableCell className="py-2 align-top">
      <FirstLine className="min-w-0 gap-2">
        <span className="truncate font-medium text-foreground" title={name}>
          {name}
        </span>
        <Badge variant="secondary" size="sm" className="shrink-0 font-normal">
          {badge}
        </Badge>
      </FirstLine>
      <p className="truncate text-xs text-muted-foreground" title={description}>
        {description}
      </p>
    </TableCell>
    <TableCell className="py-2 align-top">
      <FirstLine>{quantity}</FirstLine>
    </TableCell>
    <TableCell className="py-2 text-right align-top">
      <FirstLine className="justify-end">{price}</FirstLine>
    </TableCell>
    <TableCell className="py-2 text-right align-top">
      <FirstLine className="justify-end whitespace-nowrap tabular-nums">{amount}</FirstLine>
    </TableCell>
    <TableCell className="py-2 align-top">
      <FirstLine className="justify-end gap-1">
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <RowActionButton aria-label={`${name} actions`}>
              <MoreHorizontalIcon />
            </RowActionButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem
              className="text-destructive focus:text-destructive"
              onSelect={onRemove}
            >
              {removeLabel}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </FirstLine>
    </TableCell>
  </TableRow>
)

/** How many of an add-on, as the quote editor's: one less, the count, one more. */
const Stepper = ({
  name,
  value,
  max,
  onChange,
}: {
  name: string
  value: number
  /** None: any number. */
  max: number | null
  onChange: (value: number) => void
}) => (
  <div className="flex items-center">
    <Button
      type="button"
      variant="ghost"
      size="icon"
      className="h-7 w-7"
      disabled={value <= 1}
      onClick={() => onChange(value - 1)}
      aria-label={`Fewer ${name}`}
    >
      <Minus className="h-3 w-3" />
    </Button>
    <span className="w-6 text-center tabular-nums" aria-live="polite">
      {value}
    </span>
    <Button
      type="button"
      variant="ghost"
      size="icon"
      className="h-7 w-7"
      disabled={max !== null && value >= max}
      onClick={() => onChange(value + 1)}
      aria-label={`More ${name}`}
    >
      <Plus className="h-3 w-3" />
    </Button>
  </div>
)
