import { Badge, Tooltip, TooltipContent, TooltipTrigger, cn } from '@md/ui'
import { ReactNode } from 'react'
import { Link } from 'react-router'

import { ANY_CURRENCY } from '@/features/plans/currencies/PlanPrice'
import { orderCurrencies } from '@/features/plans/currencies/priceCells'
import { CONTAINER } from '@/features/plans/storefront/parts'
import { billsNothing, compactMoney, soldCurrencies } from '@/features/plans/storefront/planPrice'
import { usePlanCoupons } from '@/features/plans/usePlanCoupons'
import { couponGivesLabel } from '@/features/productCatalog/coupons/discountLabel'
import { PlanOverview } from '@/rpc/api/plans/v1/models_pb'

const Fact = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex min-w-0 flex-col gap-0.5 px-3.5 py-2.5 [&:nth-child(n+2)]:border-l-[0.5px] [&:nth-child(n+2)]:border-foreground/[0.08] max-sm:[&:nth-child(3)]:border-l-0 max-sm:[&:nth-child(n+3)]:border-t-[0.5px]">
    <dt className="text-xs text-muted-foreground">{label}</dt>
    <dd className="m-0 flex min-w-0 flex-col items-start gap-0.5 tabular-nums">{children}</dd>
  </div>
)

/** A plan's figures in a frame: subscriptions, MRR, where it sells and its coupons. */
export const PlanFacts = ({
  plan,
  currency,
  tenantCurrencies,
  reportingCurrency,
}: {
  plan: PlanOverview
  currency?: string
  tenantCurrencies: string[]
  reportingCurrency?: string
}) => {
  const coupons = usePlanCoupons(plan.id, 5)
  const more = coupons.total - (coupons.featured ? 1 : 0)
  const sold = orderCurrencies(soldCurrencies(plan, tenantCurrencies), currency ?? '')
  const unpriced = tenantCurrencies.filter(code => !sold.includes(code))
  const free = billsNothing(plan)

  return (
    <dl className={cn(CONTAINER, 'm-0 grid grid-cols-2 sm:grid-cols-4')}>
      <Fact label="Subscriptions">{plan.subscriptionCount}</Fact>
      <Fact label="MRR">
        {plan.mrr !== undefined && reportingCurrency
          ? compactMoney(plan.mrr, reportingCurrency)
          : '—'}
      </Fact>
      <Fact label="Sold in">
        <span>{free ? ANY_CURRENCY : sold.length ? sold.join(', ') : '—'}</span>
        {!free && unpriced.length > 0 && (
          <Tooltip>
            <TooltipTrigger asChild>
              <Badge asChild size="sm" variant="warning" className="mt-0.5 cursor-default">
                <button type="button">Not in {unpriced.join(', ')}</button>
              </Badge>
            </TooltipTrigger>
            <TooltipContent className="max-w-64 text-xs font-normal">
              Not priced in {unpriced.join(' or ')}: the plan can&rsquo;t be sold there, and the
              pricing page leaves it out.
            </TooltipContent>
          </Tooltip>
        )}
      </Fact>
      <Fact label="Coupons">
        {coupons.featured ? (
          <Tooltip>
            <TooltipTrigger asChild>
              <span className="max-w-full cursor-default truncate font-mono text-xs leading-5">
                {coupons.featured.code}
              </span>
            </TooltipTrigger>
            <TooltipContent className="max-w-64 text-xs font-normal">
              {couponGivesLabel(coupons.featured)}
              {coupons.featured.description && ` · ${coupons.featured.description}`}
            </TooltipContent>
          </Tooltip>
        ) : (
          'None'
        )}
        {more > 0 && (
          <Link
            to={`${plan.localId}?more=coupons`}
            className="rounded-sm text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          >
            +{more} more
          </Link>
        )}
      </Fact>
    </dl>
  )
}
