import {
  createConnectQueryKey,
  skipToken,
  useMutation,
  useQuery as useConnectQuery,
} from '@connectrpc/connect-query'
import { useQueryClient } from '@tanstack/react-query'
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Form,
  MultiSelectFormField,
  MultiSelectItem,
  TextareaFormField,
} from '@ui/components'
import { ChevronDown } from 'lucide-react'
import { FunctionComponent, useEffect, useId, useState } from 'react'
import { toast } from 'sonner'
import { z } from 'zod'

import { CopyToClipboardButton } from '@/components/CopyToClipboard'
import { Gate } from '@/components/Gate'
import { LocalId } from '@/components/LocalId'
import { PanelFooter, PanelHead, PanelSection } from '@/components/layouts'
import { EntityActivityTimeline } from '@/features/activity/EntityActivityTimeline'
import { fromDraft, isOpen, toDraft } from '@/features/eligibility/eligibility'
import {
  CouponDiscountField,
  CouponDurationField,
  CouponGivesField,
  CouponOfferField,
  MoreConditions,
} from '@/features/productCatalog/coupons/CouponTermsFields'
import { CouponStatusChip } from '@/features/productCatalog/coupons/CouponsTable'
import {
  couponDate,
  chargesFormOf,
  chargesSummary,
  couponChargesOf,
  couponDiscountOf,
  hasCouponTerms,
  otherAmountsOf,
  parseCouponDate,
} from '@/features/productCatalog/coupons/couponTerms'
import {
  couponAppliesTo,
  couponGivesLine,
  couponStatus,
  couponWhoLine,
} from '@/features/productCatalog/coupons/couponWords'
import { getCountryName } from '@/features/settings/utils'
import { useQueryState } from '@/hooks/useQueryState'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { rpcErrorMessage } from '@/lib/rpcError'
import { schemas } from '@/lib/schemas'
import {
  editCoupon,
  getCoupon,
  listCoupons,
  removeCoupon,
  updateCouponStatus,
} from '@/rpc/api/coupons/v1/coupons-CouponsService_connectquery'
import { CouponAction } from '@/rpc/api/coupons/v1/coupons_pb'
import { CouponDiscount_CreditScope } from '@/rpc/api/coupons/v1/models_pb'
import { listOffers } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { listPlans } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { parseAndFormatDateOptional } from '@/utils/date'

import type { CouponTermsFormFields } from '@/features/productCatalog/coupons/CouponTermsFields'
import type { Control } from 'react-hook-form'

/** The coupon open beside the list: its terms in words, the short form, its activity. */
export const CouponDetails: FunctionComponent<{ couponLocalId: string; onClose: () => void }> = ({
  couponLocalId,
  onClose,
}) => {
  const queryClient = useQueryClient()

  const query = useQuery(
    getCoupon,
    couponLocalId
      ? {
          couponLocalId: couponLocalId,
        }
      : skipToken
  )

  const invalidate = async () => {
    await Promise.all([
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: listCoupons.parent, cardinality: undefined }),
      }),
      // An offer lists the coupons giving it.
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: listOffers, cardinality: undefined }),
      }),
    ])
  }

  const editCouponMut = useMutation(editCoupon, {
    onSuccess: async () => {
      await invalidate()
      toast.success('Coupon updated')
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The coupon could not be updated')),
  })

  const removeCouponMut = useMutation(removeCoupon, {
    onSuccess: async () => {
      await invalidate()
      onClose()
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The coupon could not be removed')),
  })

  const updateCouponStatusMut = useMutation(updateCouponStatus, {
    onSuccess: invalidate,
    onError: error => toast.error(rpcErrorMessage(error, 'The coupon status could not be changed')),
  })

  const plansQuery = useConnectQuery(listPlans, { pagination: { page: 0, perPage: 100 } })
  const [eligibility, setEligibility] = useState(() => toDraft(undefined))
  // As loaded or last saved: the footer shows once the form or the rule differs.
  const [savedEligibility, setSavedEligibility] = useState(eligibility)
  const formId = useId()

  const [, setTab] = useQueryState<string>('filter', '')

  const methods = useZodForm({
    schema: schemas.coupons.editComponentSchema,
    defaultValues: {
      description: '',
      gives: 'discount',
      discountType: 'percentage',
      percentage: undefined,
      planIds: [],
      addOnIds: [],
      otherAmounts: [],
      duration: undefined,
      durationMonths: undefined,
      ...chargesFormOf(undefined),
    },
  })
  const termsControl = methods.control as unknown as Control<CouponTermsFormFields>

  const onSubmit = async (data: z.infer<typeof schemas.coupons.editComponentSchema>) => {
    const common = {
      couponId: coupon?.id,
      description: data.description,
      planIds: data.planIds ?? [],
      // Left out keeps a date: an empty one clears it.
      validFrom: data.validFrom ? couponDate(data.validFrom) : coupon?.validFrom ? '' : undefined,
      expiresAt: data.expiresAt ? couponDate(data.expiresAt) : coupon?.expiresAt ? '' : undefined,
      // An empty rule removes it: anyone holding the code redeems.
      eligibility: fromDraft(eligibility),
    }
    // Saved: what is in the form becomes what Cancel returns to. Errors are toasted.
    const saved = () => {
      methods.reset(methods.getValues())
      setSavedEligibility(eligibility)
    }
    if (data.gives === 'offer') {
      // Unset keeps the offer: another one is sent only when chosen.
      await editCouponMut
        .mutateAsync({
          ...common,
          terms:
            data.offerId !== coupon?.offer?.id
              ? { case: 'offerId' as const, value: data.offerId }
              : undefined,
          addOnIds: [],
        })
        .then(saved, () => undefined)
      return
    }
    // Existing redemptions keep the months they were made with: this reaches later ones.
    const months =
      data.discountType === 'credit' || data.duration === undefined
        ? {}
        : data.duration === 'months'
          ? { durationMonths: data.durationMonths }
          : { clearDurationMonths: true }
    await editCouponMut
      .mutateAsync({
        ...common,
        ...months,
        terms: { case: 'discount' as const, value: couponDiscountOf(data) },
        addOnIds: data.addOnIds ?? [],
        charges: data.discountType === 'credit' ? undefined : couponChargesOf(data),
      })
      .then(saved, () => undefined)
  }

  const gives = methods.watch('gives')
  const discountType = methods.watch('discountType')
  const duration = methods.watch('duration')

  const coupon = query.data?.coupon
  // The server rejects switching a coupon between promotional credit and a discount.
  const isCreditCoupon = coupon?.discount?.discountType?.case === 'credit'
  // Redeemed: its discount stays as it is, as a redemption reads it off the coupon.
  const redeemed = (coupon?.redemptionCount ?? 0) > 0

  // The form from the coupon: when it loads or changes, and on Cancel.
  const resetFromCoupon = () => {
    if (!coupon) return

    const loaded = toDraft(coupon.eligibility)
    setEligibility(loaded)
    setSavedEligibility(loaded)
    const terms = {
      addOnIds: coupon.addOnIds ?? [],
      ...chargesFormOf(coupon.charges),
      validFrom: parseCouponDate(coupon.validFrom),
      expiresAt: parseCouponDate(coupon.expiresAt),
    }
    if (!coupon.discount) {
      methods.reset({
        validFrom: terms.validFrom,
        expiresAt: terms.expiresAt,
        description: coupon.description,
        gives: 'offer',
        offerId: coupon.offer?.id ?? '',
        planIds: coupon.planIds ?? [],
      })
      return
    }
    const kind = coupon.discount.discountType
    if (kind?.case === 'credit') {
      methods.reset({
        ...terms,
        description: coupon.description,
        gives: 'discount',
        discountType: 'credit',
        creditAmount: kind.value.amount,
        currency: kind.value.currency,
        creditExpiresInDays: kind.value.expiresInDays,
        creditSubscriptionOnly: kind.value.scope === CouponDiscount_CreditScope.SUBSCRIPTION,
        otherAmounts: otherAmountsOf(kind.value),
        planIds: coupon.planIds ?? [],
      })
      return
    }

    methods.reset({
      ...terms,
      // A coupon counting invoices, made before months, keeps counting them.
      duration:
        coupon.recurringValue === undefined
          ? coupon.durationMonths
            ? 'months'
            : 'forever'
          : undefined,
      durationMonths: coupon.durationMonths,
      otherAmounts: kind?.case === 'fixed' ? otherAmountsOf(kind.value) : [],
      amount:
        coupon.discount?.discountType?.case === 'fixed'
          ? coupon.discount.discountType.value.amount
          : undefined,
      currency:
        coupon.discount?.discountType?.case === 'fixed'
          ? coupon.discount.discountType.value.currency
          : '',
      description: coupon.description,
      gives: 'discount',
      discountType: kind?.case,
      percentage:
        coupon.discount?.discountType?.case === 'percentage'
          ? coupon.discount.discountType.value.percentage
          : undefined,
      planIds: coupon.planIds ?? [],
    })
  }
  useEffect(resetFromCoupon, [coupon?.id])

  const dirty =
    methods.formState.isDirty || JSON.stringify(eligibility) !== JSON.stringify(savedEligibility)

  if (!coupon) {
    return <div className="h-40 animate-pulse p-4" />
  }
  const kind = coupon.discount?.discountType
  const fixed = kind?.case === 'fixed' ? kind.value : undefined
  const credit = kind?.case === 'credit' ? kind.value : undefined
  const amountsOf = fixed ?? credit
  const otherAmounts = amountsOf ? otherAmountsOf(amountsOf) : []
  const termsSet = hasCouponTerms({
    validFrom: parseCouponDate(coupon.validFrom),
    expiresAt: parseCouponDate(coupon.expiresAt),
    otherAmounts,
    creditExpiresInDays: credit?.expiresInDays,
    creditSubscriptionOnly: credit?.scope === CouponDiscount_CreditScope.SUBSCRIPTION,
    addOnCount: coupon.addOnIds.length,
    charges: chargesFormOf(coupon.charges),
    eligibility: isOpen(coupon.eligibility) ? undefined : coupon.eligibility,
  })

  // Named while few, counted otherwise.
  const planNames = coupon.planIds.flatMap(
    id => plansQuery.data?.plans.find(p => p.id === id)?.name ?? []
  )
  const appliesTo =
    planNames.length && planNames.length === coupon.planIds.length && planNames.length <= 3
      ? [
          planNames.join(', '),
          coupon.addOnIds.length && couponAppliesTo({ planIds: [], addOnIds: coupon.addOnIds }),
          chargesSummary(chargesFormOf(coupon.charges)),
        ]
          .filter(Boolean)
          .join(' · ')
      : couponAppliesTo(coupon)

  const actions = (
    <Gate perm="catalog:manage">
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="secondary" size="sm" className="h-7 gap-1.5 pr-2">
            Actions
            <ChevronDown className="h-3.5 w-3.5 text-muted-foreground" aria-hidden />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          {coupon.archivedAt !== undefined ? (
            <DropdownMenuItem
              key="enable"
              onClick={() =>
                updateCouponStatusMut
                  .mutateAsync({ action: CouponAction.ENABLE, couponId: coupon.id })
                  .then(() => setTab('active'))
              }
            >
              Restore & enable
            </DropdownMenuItem>
          ) : coupon.disabled ? (
            <DropdownMenuItem
              key="enable"
              onClick={() =>
                updateCouponStatusMut
                  .mutateAsync({ action: CouponAction.ENABLE, couponId: coupon.id })
                  .then(() => setTab('active'))
              }
            >
              Enable
            </DropdownMenuItem>
          ) : (
            <DropdownMenuItem
              key="disable"
              onClick={() =>
                updateCouponStatusMut
                  .mutateAsync({ action: CouponAction.DISABLE, couponId: coupon.id })
                  .then(() => setTab('inactive'))
              }
            >
              Disable
            </DropdownMenuItem>
          )}

          {coupon.archivedAt ? null : (
            <DropdownMenuItem
              key="archive"
              onClick={() =>
                updateCouponStatusMut
                  .mutateAsync({ action: CouponAction.ARCHIVE, couponId: coupon.id })
                  .then(() => setTab('archived'))
              }
            >
              Archive
            </DropdownMenuItem>
          )}

          {coupon.lastRedemptionAt ? null : (
            <DropdownMenuItem
              key="delete"
              variant="destructive"
              onClick={() => removeCouponMut.mutateAsync({ couponId: coupon.id })}
            >
              Delete
            </DropdownMenuItem>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
    </Gate>
  )

  return (
    <div className="divide-y divide-border">
      <PanelHead
        title={
          <div className="flex items-center gap-2">
            <CopyToClipboardButton
              text={coupon.code}
              buttonVariant="ghost"
              buttonClassName="h-7 px-1.5 font-mono text-base font-semibold"
            />
            <CouponStatusChip status={couponStatus(coupon)} />
          </div>
        }
        actions={actions}
        onClose={onClose}
      />

      <dl className="grid grid-cols-[8rem_1fr] gap-x-3 gap-y-1.5 px-4 py-3 text-sm">
        <dt className="text-muted-foreground">Gives</dt>
        <dd>{couponGivesLine(coupon)}</dd>
        <dt className="text-muted-foreground">Who can redeem it</dt>
        <dd>{couponWhoLine(coupon, code => getCountryName(code))}</dd>
        <dt className="text-muted-foreground">Applies to</dt>
        <dd>{appliesTo}</dd>
        <dt className="text-muted-foreground">Redeemed</dt>
        <dd className="tabular-nums">
          {coupon.redemptionCount} / {coupon.redemptionLimit ?? '∞'}
          {coupon.lastRedemptionAt && (
            <span className="text-muted-foreground">
              {' '}
              · last {parseAndFormatDateOptional(coupon.lastRedemptionAt)}
            </span>
          )}
        </dd>
        <dt className="text-muted-foreground">Per customer</dt>
        <dd>{isCreditCoupon ? 'Once' : coupon.reusable ? 'Reusable' : 'Once'}</dd>
        <dt className="text-muted-foreground">ID</dt>
        <dd>
          <LocalId localId={coupon.localId} className="max-w-24" />
        </dd>
      </dl>

      <Form {...methods}>
        <form id={formId} className="space-y-5 px-4 py-4" onSubmit={methods.handleSubmit(onSubmit)}>
          <TextareaFormField
            name="description"
            label="Description"
            control={methods.control}
            placeholder="YC deal: 30% off for the first 6 months"
          />

          <CouponGivesField control={termsControl} fixed />

          {gives === 'offer' ? (
            <CouponOfferField control={termsControl} current={coupon.offer} />
          ) : (
            <>
              <fieldset disabled={redeemed} className="space-y-1">
                <CouponDiscountField
                  control={termsControl}
                  locked={isCreditCoupon ? ['percentage', 'fixed'] : ['credit']}
                />
                {redeemed && (
                  <p className="text-xs text-muted-foreground">
                    Redeemed, so its discount can no longer change. Create a new coupon to offer
                    another.
                  </p>
                )}
              </fieldset>
              {discountType !== 'credit' && duration !== undefined && (
                <CouponDurationField
                  control={termsControl}
                  note="Existing redemptions keep theirs."
                />
              )}
            </>
          )}

          <MultiSelectFormField
            name="planIds"
            label="Plans"
            control={methods.control}
            placeholder="All plans"
            hasSearch
          >
            {plansQuery.data?.plans?.map(plan => (
              <MultiSelectItem key={plan.id} value={plan.id}>
                {plan.name}
              </MultiSelectItem>
            ))}
          </MultiSelectFormField>

          <MoreConditions
            key={coupon.id}
            control={termsControl}
            kind={gives === 'offer' ? 'offer' : discountType}
            eligibility={eligibility}
            onEligibilityChange={setEligibility}
            defaultOpen={termsSet}
            redeemedAmounts={redeemed ? otherAmounts.length : undefined}
          />
        </form>
      </Form>

      <PanelSection title="Activity">
        <EntityActivityTimeline
          entityType="coupon"
          entityId={coupon.id}
          emptyLabel="No activity yet for this coupon"
        />
      </PanelSection>

      {dirty && (
        <Gate perm="catalog:manage">
          <PanelFooter>
            <Button type="button" variant="ghost" size="sm" onClick={resetFromCoupon}>
              Cancel
            </Button>
            <Button
              type="submit"
              form={formId}
              variant="primary"
              size="sm"
              disabled={editCouponMut.isPending}
            >
              Save changes
            </Button>
          </PanelFooter>
        </Gate>
      )}
    </div>
  )
}
