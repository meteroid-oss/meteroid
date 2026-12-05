import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
  Input,
} from '@md/ui'
import { Coins, Gift, Tag, Ticket } from 'lucide-react'
import { useState } from 'react'

import type { TrialTerms } from '@/rpc/api/plans/v1/models_pb'
import type { ReactNode } from 'react'

/** What a deal's first phase can be discounted with, besides a discount on the invoice. */
export interface DiscountChoices {
  /** Start offers: one at a time, a pick takes the place of the current one. */
  offers: {
    id: string
    name: string
    detail?: string
    /** The offer's trial, when it gives one: it is then also a choice of free trial. */
    trial?: TrialTerms
    onPick: () => void
  }[]
  coupons: { id: string; code: string; detail?: string; onPick: () => void }[]
  /** A credit over the phase, where it can carry one (a later phase). */
  credit?: () => void
}

export const ChoiceIcon = ({ children }: { children: ReactNode }) => (
  <span className="flex size-[22px] shrink-0 items-center justify-center rounded-md bg-foreground/[0.06] text-muted-foreground [&_svg]:!size-3.5">
    {children}
  </span>
)

export const Choice = ({
  icon,
  title,
  detail,
  onSelect,
}: {
  icon: ReactNode
  title: string
  detail?: string
  onSelect: () => void
}) => (
  <DropdownMenuItem onSelect={onSelect} className="items-center gap-2">
    <ChoiceIcon>{icon}</ChoiceIcon>
    <span className="flex min-w-0 flex-col">
      <span className="truncate">{title}</span>
      {detail && <span className="truncate text-xs text-muted-foreground">{detail}</span>}
    </span>
  </DropdownMenuItem>
)

/**
 * The ways to discount a deal's first phase, in one searchable menu: a discount on the invoice,
 * an offer and a coupon code in sub-menus. Typing lists the matches flat.
 */
export const DiscountMenu = ({
  trigger,
  choices,
  onInvoiceDiscount,
  align = 'start',
}: {
  trigger: ReactNode
  choices: DiscountChoices
  /** Opens the discount on the invoice; none where the edition has none. */
  onInvoiceDiscount?: () => void
  align?: 'start' | 'center' | 'end'
}) => {
  const [search, setSearch] = useState('')
  const q = search.trim().toLowerCase()
  const matches = (...texts: (string | undefined)[]) =>
    !q || texts.join(' ').toLowerCase().includes(q)

  const invoice = onInvoiceDiscount && matches('discount on the invoice percent amount') && (
    <DropdownMenuItem onSelect={() => setTimeout(onInvoiceDiscount)} className="gap-2">
      <ChoiceIcon>
        <Tag />
      </ChoiceIcon>
      Discount on the invoice…
    </DropdownMenuItem>
  )
  const credit = choices.credit && matches('credit amount') && (
    <DropdownMenuItem onSelect={() => setTimeout(choices.credit!)} className="gap-2">
      <ChoiceIcon>
        <Coins />
      </ChoiceIcon>
      Credit…
    </DropdownMenuItem>
  )
  const offers = choices.offers.filter(o => matches(o.name, o.detail))
  const coupons = choices.coupons.filter(c => matches(c.code, c.detail))
  const offerItems = offers.map(o => (
    <Choice key={o.id} icon={<Gift />} title={o.name} detail={o.detail} onSelect={o.onPick} />
  ))
  const couponItems = coupons.map(c => (
    <Choice key={c.id} icon={<Ticket />} title={c.code} detail={c.detail} onSelect={c.onPick} />
  ))

  return (
    <DropdownMenu modal={false} onOpenChange={open => !open && setSearch('')}>
      <DropdownMenuTrigger asChild>{trigger}</DropdownMenuTrigger>
      <DropdownMenuContent align={align} className="w-[300px]">
        <Input
          value={search}
          onChange={e => setSearch(e.target.value)}
          // The menu's own typeahead would take the keys.
          onKeyDown={e => e.stopPropagation()}
          placeholder="Search discounts, offers and coupons…"
          aria-label="Search discounts, offers and coupons"
          className="mb-1 h-8"
        />
        {invoice}
        {credit}
        {q ? (
          <>
            {offerItems}
            {couponItems}
            {!invoice && !credit && !offers.length && !coupons.length && (
              <p className="px-2 py-1.5 text-xs text-muted-foreground">No discount found.</p>
            )}
          </>
        ) : (
          <>
            {offers.length > 0 && (
              <DropdownMenuSub>
                <DropdownMenuSubTrigger className="gap-2">
                  <ChoiceIcon>
                    <Gift />
                  </ChoiceIcon>
                  {/* The label takes the room: the count sits right, by the submenu's chevron. */}
                  <span className="flex-1">Offer</span>
                  <span className="text-xs tabular-nums text-muted-foreground">
                    {offers.length}
                  </span>
                </DropdownMenuSubTrigger>
                <DropdownMenuSubContent className="w-[280px]">
                  {offerItems}
                  <p className="px-2 pb-1.5 pt-1 text-xs text-muted-foreground">
                    One start offer at a time: it takes the place of the current one.
                  </p>
                </DropdownMenuSubContent>
              </DropdownMenuSub>
            )}
            {coupons.length > 0 && (
              <DropdownMenuSub>
                <DropdownMenuSubTrigger className="gap-2">
                  <ChoiceIcon>
                    <Ticket />
                  </ChoiceIcon>
                  <span className="flex-1">Coupon code</span>
                  <span className="text-xs tabular-nums text-muted-foreground">
                    {coupons.length}
                  </span>
                </DropdownMenuSubTrigger>
                <DropdownMenuSubContent className="w-[280px]">{couponItems}</DropdownMenuSubContent>
              </DropdownMenuSub>
            )}
            {!invoice && !credit && !offers.length && !coupons.length && (
              <p className="px-2 py-1.5 text-xs text-muted-foreground">
                No offer or coupon to add.
              </p>
            )}
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
