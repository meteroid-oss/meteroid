import { Badge, HoverCard, HoverCardContent, HoverCardTrigger } from '@md/ui'
import { ArrowUpRightIcon } from 'lucide-react'
import { ReactNode } from 'react'
import { Link } from 'react-router'

import { ANY_CURRENCY } from '@/features/plans/currencies/PlanPrice'
import { orderCurrencies } from '@/features/plans/currencies/priceCells'
import { billsNothing, compactMoney, soldCurrencies } from '@/features/plans/storefront/planPrice'
import { type Reading, readPrice } from '@/features/plans/storefront/priceReading'
import { usePlanCoupons } from '@/features/plans/usePlanCoupons'
import { couponGivesLabel } from '@/features/productCatalog/coupons/discountLabel'
import { useBasePath } from '@/hooks/useBasePath'
import { useCurrency } from '@/hooks/useCurrency'
import { useQuery } from '@/lib/connectrpc'
import { PlanOverview, PlanStatus, PlanType } from '@/rpc/api/plans/v1/models_pb'
import { listTenantCurrencies } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

interface Props {
  plan: PlanOverview
  /** Its price as the caller reads it (the pricing page card's); else the plans list's headline. */
  price?: Reading
  /** The currency to read the price in; else the plan's first. */
  currency?: string
  /** The plan's name, or a chip naming it. */
  children: ReactNode
  align?: 'start' | 'center' | 'end'
}

/**
 * A plan at a glance, on hovering its name: what it is, its price and what comes on top, who is on
 * it, where it sells, its coupon, and a way to open it. As a profile card does for a person.
 */
export const PlanHoverCard = ({ plan, price, currency, children, align = 'start' }: Props) => (
  <HoverCard openDelay={400} closeDelay={80}>
    <HoverCardTrigger asChild>{children}</HoverCardTrigger>
    <HoverCardContent
      align={align}
      className="w-80 overflow-hidden p-0"
      // Rendered in a portal, but React still bubbles its clicks to the row it sits in.
      onClick={event => event.stopPropagation()}
    >
      <PlanSummary plan={plan} price={price} currency={currency} />
    </HoverCardContent>
  </HoverCard>
)

const STATUS: Partial<Record<PlanStatus, string>> = {
  [PlanStatus.DRAFT]: 'Draft',
  [PlanStatus.INACTIVE]: 'Inactive',
  [PlanStatus.ARCHIVED]: 'Archived',
}

const TYPE: Record<PlanType, string> = {
  [PlanType.STANDARD]: 'Standard',
  [PlanType.FREE]: 'Free',
  [PlanType.CUSTOM]: 'Custom',
}

const PlanSummary = ({
  plan,
  price,
  currency,
}: {
  plan: PlanOverview
  price?: Reading
  currency?: string
}) => {
  const basePath = useBasePath()
  const reportingCurrency = useCurrency().currency
  const tenantCurrencies = useQuery(listTenantCurrencies).data?.currencies ?? []
  const coupons = usePlanCoupons(plan.id, 5)

  const sold = orderCurrencies(
    soldCurrencies(plan, tenantCurrencies),
    currency ?? reportingCurrency ?? ''
  )
  const unpriced = tenantCurrencies.filter(code => !sold.includes(code))
  const free = billsNothing(plan)
  const reading = price ?? readPrice(plan, undefined, currency ?? sold[0], undefined)
  const status = STATUS[plan.planStatus]
  const trialDays = plan.trial?.terms?.durationDays
  const more = coupons.total - (coupons.featured ? 1 : 0)
  const kind = [
    plan.productFamilyName,
    plan.salesLed ? 'Contact sales' : TYPE[plan.planType],
    trialDays ? `${trialDays}-day trial` : undefined,
  ].filter(Boolean)

  return (
    <div className="text-[13px]">
      {/* One left edge for all of it: the name, the price, the facts. */}
      <div className="px-4 pb-3.5 pt-3.5">
        <div className="flex items-center gap-2">
          <span className="min-w-0 truncate text-sm font-medium leading-5">{plan.name}</span>
          {status && (
            <Badge size="sm" variant="secondary">
              {status}
            </Badge>
          )}
          {plan.activeVersion && (
            <span className="ml-auto shrink-0 text-xs tabular-nums text-faint-foreground">
              v{plan.activeVersion.version}
              {plan.hasDraftVersion && ', draft open'}
            </span>
          )}
        </div>
        <p className="truncate text-xs leading-5 text-muted-foreground">{kind.join(' · ')}</p>
        {plan.description && (
          <p className="mt-1 line-clamp-2 text-xs text-muted-foreground">{plan.description}</p>
        )}

        <div className="mt-3 text-xl font-semibold leading-7 tabular-nums tracking-tight [&_span]:text-[13px] [&_span]:font-normal [&_span]:tracking-normal">
          {reading.headline}
        </div>
        {reading.extras.length > 0 && (
          <ul className="space-y-0.5 text-xs leading-4 text-muted-foreground">
            {reading.extras.slice(0, 3).map(extra => (
              <li key={extra} className="truncate">
                {extra}
              </li>
            ))}
            {reading.extras.length > 3 && (
              <li className="text-faint-foreground">+{reading.extras.length - 3} more</li>
            )}
          </ul>
        )}
      </div>

      <dl className="m-0 grid grid-cols-[88px_minmax(0,1fr)] gap-x-3 gap-y-1.5 border-t-[0.5px] border-foreground/[0.102] px-4 py-3 text-xs">
        <Fact label="Subscriptions">{plan.subscriptionCount}</Fact>
        <Fact label="MRR">
          {plan.mrr !== undefined && reportingCurrency
            ? compactMoney(plan.mrr, reportingCurrency)
            : '—'}
        </Fact>
        <Fact label="Sold in">
          {free ? ANY_CURRENCY : sold.length ? sold.join(', ') : '—'}
          {!free && unpriced.length > 0 && (
            <span className="text-warning"> · not in {unpriced.join(', ')}</span>
          )}
        </Fact>
        {coupons.featured && (
          <Fact label="Coupon">
            <span className="font-medium">{coupons.featured.code}</span>
            <span className="text-muted-foreground">
              {' '}
              · {couponGivesLabel(coupons.featured)}
              {more > 0 && ` · +${more} more`}
            </span>
          </Fact>
        )}
      </dl>

      <div className="flex h-9 items-center justify-between gap-3 border-t-[0.5px] border-foreground/[0.102] px-4 text-xs">
        <span className="truncate font-mono text-faint-foreground">{plan.localId}</span>
        <Link
          to={`${basePath}/plans/${plan.localId}`}
          className="inline-flex shrink-0 items-center gap-0.5 rounded-sm text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          Open plan <ArrowUpRightIcon size={12} />
        </Link>
      </div>
    </div>
  )
}

/** A label and its value, on one line: the values share one left edge. */
const Fact = ({ label, children }: { label: string; children: ReactNode }) => (
  <>
    <dt className="text-faint-foreground">{label}</dt>
    <dd className="m-0 min-w-0 tabular-nums text-foreground">{children}</dd>
  </>
)

/** A plan's name that opens its hover card: quiet until hovered, then underlined. */
export const planNameTrigger =
  'rounded-sm underline-offset-[3px] decoration-foreground/30 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring'
