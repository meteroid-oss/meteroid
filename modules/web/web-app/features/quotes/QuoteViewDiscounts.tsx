import { GrantChips } from '@/features/offers/GrantChips'
import { couponTermsLabel, documentGrantChips } from '@/features/quotes/quoteTerms'

import type { QuoteCouponTerms } from '@/rpc/api/quotes/v1/models_pb'

export const QuoteDiscounts = ({ coupons }: { coupons: QuoteCouponTerms[] }) => {
  if (coupons.length === 0) return null
  return (
    <section className="mb-8">
      <h3 className="border-b border-foreground/15 pb-3 text-md font-medium text-muted-foreground">
        Discounts
      </h3>
      <dl className="text-sm">
        {coupons.map((coupon, index) => (
          <div
            key={`${coupon.code}-${index}`}
            className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1 border-b border-foreground/10 px-3 py-3 last:border-b-0 sm:px-4"
          >
            <dt className="min-w-0">
              <span className="font-mono font-medium text-foreground">{coupon.code}</span>
              {coupon.description && (
                <div className="mt-0.5 whitespace-pre-line text-xs text-muted-foreground">
                  {coupon.description}
                </div>
              )}
            </dt>
            <dd className="text-right text-foreground">
              {couponTermsLabel(coupon)}
              {!coupon.discount && coupon.offer && coupon.offer.grants.length > 0 && (
                <div className="mt-1 flex justify-end">
                  <GrantChips chips={documentGrantChips(coupon.offer)} />
                </div>
              )}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  )
}
