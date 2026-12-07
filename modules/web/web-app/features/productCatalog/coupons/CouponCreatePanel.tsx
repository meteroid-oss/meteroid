import { createConnectQueryKey, useMutation, useQuery } from '@connectrpc/connect-query'
import { useQueryClient } from '@tanstack/react-query'
import { Button, Form, InputFormField, MultiSelectFormField, MultiSelectItem } from '@ui/components'
import { customAlphabet } from 'nanoid'
import { FunctionComponent, useEffect, useState } from 'react'
import { useNavigate } from 'react-router'
import { toast } from 'sonner'
import { z } from 'zod'

import { DiscardChangesDialog, PanelFooter, PanelHead } from '@/components/layouts'
import { hasSlot } from '@/edition'
import { emptyEligibility, fromDraft, isOpen } from '@/features/eligibility/eligibility'
import {
  CouponDiscountField,
  CouponDurationField,
  CouponGivesField,
  CouponOfferField,
  MoreConditions,
} from '@/features/productCatalog/coupons/CouponTermsFields'
import {
  couponChargesOf,
  couponDate,
  couponDiscountOf,
} from '@/features/productCatalog/coupons/couponTerms'
import { CatalogEditPanel } from '@/features/productCatalog/generic/CatalogEditPanel'
import { useZodForm } from '@/hooks/useZodForm'
import { rpcErrorMessage } from '@/lib/rpcError'
import { schemas } from '@/lib/schemas'
import { createCoupon, listCoupons } from '@/rpc/api/coupons/v1/coupons-CouponsService_connectquery'
import { listOffers } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { listPlans } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'

import type { CouponTermsFormFields } from '@/features/productCatalog/coupons/CouponTermsFields'
import type { Control } from 'react-hook-form'

const nanoid = customAlphabet('23456789ABCDEFGHJKLMNPQRSTUVWXYZ')

interface CouponCreatePanelProps {
  /** Prefills the plans. */
  planId?: string
  /** Opened in place (a plan's coupons): a side panel, called once saved or closed. */
  onClose?: () => void
}

/**
 * New coupon: docked beside the coupons list where a coupon's details open (route `add-coupon`),
 * or in a side panel over the page that opened it (`onClose`).
 */
export const CouponCreatePanel: FunctionComponent<CouponCreatePanelProps> = ({
  planId,
  onClose,
}) => {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  // Rendered by the coupons page: '.' is the list.
  const close = onClose ?? (() => navigate('.'))
  const [confirmingClose, setConfirmingClose] = useState(false)

  const createCouponMut = useMutation(createCoupon, {
    onSuccess: async () => {
      await Promise.all([
        queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({ schema: listCoupons.parent, cardinality: undefined }),
        }),
        // An offer lists the coupons giving it.
        queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({ schema: listOffers, cardinality: undefined }),
        }),
      ])
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The coupon could not be created')),
  })

  const plansQuery = useQuery(listPlans, { pagination: { page: 0, perPage: 100 } })
  const [eligibility, setEligibility] = useState(emptyEligibility)

  const methods = useZodForm({
    schema: schemas.coupons.createCouponSchema,
    defaultValues: {
      code: `${nanoid(2)}-${nanoid(7)}`,
      description: '',
      gives: 'discount',
      discountType: 'percentage',
      percentage: undefined,
      redemptionLimit: undefined,
      duration: 'forever',
      durationMonths: undefined,
      reusable: false,
      planIds: planId ? [planId] : [],
      addOnIds: [],
      otherAmounts: [],
      chargeScope: 'all',
      chargeKinds: [],
      chargeProductIds: [],
    },
  })
  const termsControl = methods.control as unknown as Control<CouponTermsFormFields>

  const gives = methods.watch('gives')
  const discountType = methods.watch('discountType')
  const kind = gives === 'offer' ? 'offer' : discountType

  // A credit coupon is redeemed once per customer: the hidden limits must not linger.
  useEffect(() => {
    if (gives === 'discount' && discountType === 'credit') {
      methods.setValue('duration', 'forever')
      methods.setValue('durationMonths', undefined)
      methods.setValue('reusable', false)
    }
  }, [gives, discountType])

  const dirty =
    methods.formState.isDirty || eligibility.restricted || eligibility.conditions.length > 0
  const requestClose = () => (dirty ? setConfirmingClose(true) : close())

  const onSubmit = (a: z.infer<typeof schemas.coupons.createCouponSchema>) => {
    const limits = {
      code: a.code,
      description: a.description,
      validFrom: couponDate(a.validFrom),
      expiresAt: couponDate(a.expiresAt),
      redemptionLimit: a.redemptionLimit,
      planIds: a.planIds ?? [],
      eligibility: isOpen(fromDraft(eligibility)) ? undefined : fromDraft(eligibility),
    }
    const request =
      a.gives === 'offer'
        ? {
            ...limits,
            terms: { case: 'offerId' as const, value: a.offerId },
            reusable: a.reusable ?? false,
            addOnIds: [],
          }
        : {
            ...limits,
            terms: { case: 'discount' as const, value: couponDiscountOf(a) },
            // Once is the first invoice; months count from the first paid period.
            recurringValue: a.discountType !== 'credit' && a.duration === 'once' ? 1 : undefined,
            durationMonths:
              a.discountType !== 'credit' && a.duration === 'months' ? a.durationMonths : undefined,
            reusable: a.discountType === 'credit' ? false : (a.reusable ?? false),
            addOnIds: a.addOnIds ?? [],
            charges: a.discountType === 'credit' ? undefined : couponChargesOf(a),
          }
    return createCouponMut.mutateAsync(request).then(() => void 0)
  }

  const fields = (
    <>
      <div className="grid grid-cols-[2fr_3fr] gap-3">
        <InputFormField
          name="code"
          label="Code"
          required
          control={methods.control}
          type="text"
          placeholder="Coupon code"
        />
        <InputFormField
          name="description"
          label="Description"
          control={methods.control}
          type="text"
          placeholder="YC deal: 30% off for the first 6 months"
        />
      </div>

      {/* Without the offers editor's module there is no catalog offer to give. */}
      {hasSlot('offers.editor') && <CouponGivesField control={termsControl} />}

      {gives === 'offer' ? (
        <CouponOfferField control={termsControl} />
      ) : (
        <>
          <CouponDiscountField control={termsControl} />
          {discountType !== 'credit' && <CouponDurationField control={termsControl} withOnce />}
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
        control={termsControl}
        kind={kind}
        creating
        eligibility={eligibility}
        onEligibilityChange={setEligibility}
      />
    </>
  )

  if (onClose)
    return (
      <CatalogEditPanel
        visible
        closePanel={onClose}
        title="New coupon"
        submitLabel="Create coupon"
        methods={methods}
        onSubmit={onSubmit}
        size="md"
        dirty={dirty}
      >
        <div className="space-y-5">{fields}</div>
      </CatalogEditPanel>
    )

  return (
    <Form {...methods}>
      <form
        onSubmit={methods.handleSubmit(async values => {
          await onSubmit(values)
          close()
        })}
      >
        <PanelHead
          title={<div className="pt-1 text-[15px] font-medium">New coupon</div>}
          onClose={requestClose}
        />
        <div className="space-y-5 px-4 py-4">{fields}</div>
        <PanelFooter>
          <Button type="button" variant="ghost" size="sm" onClick={requestClose}>
            Cancel
          </Button>
          <Button
            type="submit"
            variant="primary"
            size="sm"
            disabled={methods.formState.isSubmitting}
          >
            Create coupon
          </Button>
        </PanelFooter>
      </form>
      <DiscardChangesDialog
        open={confirmingClose}
        onKeep={() => setConfirmingClose(false)}
        onDiscard={() => {
          setConfirmingClose(false)
          close()
        }}
      />
    </Form>
  )
}
