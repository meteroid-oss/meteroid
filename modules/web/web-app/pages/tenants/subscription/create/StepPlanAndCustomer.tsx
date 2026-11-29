import { skipToken } from '@connectrpc/connect-query'
import { Button, Form, GenericFormField, Label } from '@ui/components'
import { useAtom } from 'jotai'
import { useEffect, useMemo, useRef, useState } from 'react'
import { useSearchParams } from 'react-router'
import { useWizard } from 'react-use-wizard'
import { z } from 'zod'

import { PageSection } from '@/components/layouts/shared/PageSection'
import { AddOnCouponSelector } from '@/features/addons/AddOnCouponSelector'
import { CustomerSelect } from '@/features/customers/CustomerSelect'
import { SelectionGrantsEditor } from '@/features/entitlements/rows/DraftGrantsEditor'
import { SubscribablePlanVersionSelect } from '@/features/plans/SubscribablePlanVersionSelect'
import { TypeFilter } from '@/features/resources/TypeSelect'
import {
  CreateSubscriptionPriceComponents
} from '@/features/subscriptions/pricecomponents/CreateSubscriptionPriceComponents'
import { OptionSelect } from '@/features/subscriptions/pricecomponents/OptionSelect'
import { pricingTransitions } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { createSubscriptionAtom, resourceFor } from '@/pages/tenants/subscription/create/state'
import { useSubscriptionSale } from '@/pages/tenants/subscription/create/useSubscriptionSale'
import { listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { listCoupons } from '@/rpc/api/coupons/v1/coupons-CouponsService_connectquery'
import { ListCouponRequest_CouponFilter } from '@/rpc/api/coupons/v1/coupons_pb'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { listPriceComponents } from '@/rpc/api/pricecomponents/v1/pricecomponents-PriceComponentsService_connectquery'

// TODO confirm & reset form on leave
export const StepPlanAndCustomer = () => {
  const { nextStep } = useWizard()
  const [state, setState] = useAtom(createSubscriptionAtom)
  const [searchParams] = useSearchParams()
  const [isValid, setIsValid] = useState(true)
  const [validationErrors, setValidationErrors] = useState<string[]>([])

  const customerIdFromUrl = searchParams.get('customerId')
  const planVersionIdFromUrl = searchParams.get('planVersionId')

  const methods = useZodForm({
    schema: schema,
    defaultValues: {
      customerId: state.customerId || customerIdFromUrl || undefined,
      planVersionId: state.planVersionId || planVersionIdFromUrl || undefined,
    },
  })

  const [customerId, planVersionId] = methods.watch(['customerId', 'planVersionId'])
  const [soldFor, setSoldFor] = useState<string>()

  // Reset component configs when switching plans to avoid stale component IDs
  const prevPlanVersionId = useRef(planVersionId)
  useEffect(() => {
    if (prevPlanVersionId.current && planVersionId !== prevPlanVersionId.current) {
      setState(prev => ({
        ...prev,
        option: undefined,
        components: { parameterized: [], overridden: [], extra: [], removed: [] },
        netTerms: undefined,
        phases: undefined,
      }))
    }
    prevPlanVersionId.current = planVersionId
  }, [planVersionId, setState])

  const addOnsQuery = useQuery(
    listAddOns,
    planVersionId
      ? {
        planVersionId,
        pagination: {
          perPage: 100,
          page: 0,
        },
      }
      : skipToken
  )
  const couponsQuery = useQuery(listCoupons, {
    pagination: {
      perPage: 100,
      page: 0,
    },
    filter: ListCouponRequest_CouponFilter.ACTIVE,
  })

  const planQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: planVersionId! },
    { enabled: !!planVersionId }
  )
  const sale = useSubscriptionSale({ planVersionId, customerId, option: state.option })

  const selectedPlanId = planQuery.data?.plan?.plan?.id

  const availableAddOns = addOnsQuery.data?.addOns || []
  const availableCoupons = couponsQuery.data?.coupons || []

  const isCouponAvailableForPlan = (coupon: (typeof availableCoupons)[0]) => {
    if (!coupon.planIds || coupon.planIds.length === 0) return true
    if (!selectedPlanId) return true
    return coupon.planIds.includes(selectedPlanId)
  }

  const planComponentsQuery = useQuery(
    listPriceComponents,
    planVersionId ? { planVersionId } : skipToken
  )
  const planComponents = useMemo(
    () => planComponentsQuery.data?.components ?? [],
    [planComponentsQuery.data?.components]
  )

  // Collect product ids from in-flight (not-yet-persisted) extra and overridden price components.
  // Only components with an existing productId contribute — new-product refs have no id yet.
  const extraProductIds = useMemo(() => {
    const ids = new Set<string>()
    for (const c of state.components.extra) {
      if (c.productId) ids.add(c.productId)
    }
    for (const c of state.components.overridden) {
      if (c.productId) ids.add(c.productId)
    }
    return Array.from(ids)
  }, [state.components.extra, state.components.overridden])

  const removedProductIds = useMemo(() => {
    const removedSet = new Set(state.components.removed)
    return planComponents
      .filter(c => removedSet.has(c.id) && c.productId)
      .map(c => c.productId!)
  }, [state.components.removed, planComponents])

  const onSubmit = async (data: z.infer<typeof schema>) => {
    setState({
      ...state,
      ...data,
      resourceId: resourceFor(data.customerId, state, customerIdFromUrl, searchParams.get('resourceId')),
    })
    nextStep()
  }

  // console.log([customerId, planVersionId])

  return (
    <Form {...methods}>
      <form onSubmit={methods.handleSubmit(onSubmit)}>
        <PageSection
          className="fadeIn"
          header={{
            title: 'Plan & Customer',
            subtitle: 'Choose the owner of the subscription',
          }}
        >
          <div className="flex flex-col gap-4 max-w-xl">
            <GenericFormField
              control={methods.control}
              layout="horizontal"
              label="Plan"
              name="planVersionId"
              render={({ field }) => (
                <div className="flex items-center gap-2">
                  <SubscribablePlanVersionSelect value={field.value} onChange={field.onChange} soldFor={soldFor}/>
                  <TypeFilter value={soldFor} onChange={setSoldFor} anyLabel="Sold for: any" />
                </div>
              )}
            />
            {planVersionId && sale.options.length > 1 && (
              <div className="grid gap-2 md:grid-cols-12 items-center">
                <Label className="col-span-4 text-xs font-normal text-muted-foreground">
                  Option
                </Label>
                <div className="col-span-8">
                  <OptionSelect
                    options={sale.options}
                    value={sale.option}
                    onChange={handle =>
                      setState(prev => pricingTransitions.changeOption(prev, handle))
                    }
                  />
                </div>
              </div>
            )}
            <GenericFormField
              control={methods.control}
              layout="horizontal"
              label="Customer"
              name="customerId"
              render={({ field }) => (
                <CustomerSelect value={field.value} onChange={field.onChange}/>
              )}
            />
          </div>
        </PageSection>
        {planVersionId && customerId && (
          <>
            <PageSection
              className="fadeIn"
              header={{
                title: 'Pricing',
                subtitle: 'Configure the price components attached to this subscription',
                actions: null,
              }}
            >
              {/* <div>
                <Alert variant="destructive">
                  <AlertDescription>
                    !! WIP !! This UI only works for non-parametrized price component in this
                    iteration
                  </AlertDescription>
                </Alert>
              </div> */}
              {sale.currency && sale.components && (
                <CreateSubscriptionPriceComponents
                  planComponents={sale.components}
                  currency={sale.currency}
                  planVersionId={planVersionId}
                  onValidationChange={(valid, errors) => {
                    setIsValid(valid)
                    setValidationErrors(errors)
                  }}
                />
              )}
            </PageSection>

            <PageSection
              className="fadeIn"
              header={{
                title: 'Add-ons & Discounts',
                subtitle: 'Optional enhancements and promotional offers',
              }}
            >
              <AddOnCouponSelector
                selectedAddOns={state.addOns}
                onAddOnAdd={id =>
                  setState(prev => ({ ...prev, addOns: [...prev.addOns, { addOnId: id, quantity: 1 }] }))
                }
                onAddOnRemove={id =>
                  setState(prev => ({
                    ...prev,
                    addOns: prev.addOns.filter(a => a.addOnId !== id),
                  }))
                }
                onAddOnQuantityChange={(id, qty) =>
                  setState(prev => ({
                    ...prev,
                    addOns: prev.addOns.map(a => a.addOnId === id ? { ...a, quantity: qty } : a),
                  }))
                }
                availableAddOns={availableAddOns}
                selectedCoupons={state.coupons}
                onCouponAdd={id =>
                  setState(prev => ({
                    ...prev,
                    coupons: [...prev.coupons, { couponId: id }],
                  }))
                }
                onCouponRemove={id =>
                  setState(prev => ({
                    ...prev,
                    coupons: prev.coupons.filter(c => c.couponId !== id),
                  }))
                }
                availableCoupons={availableCoupons}
                isCouponAvailable={isCouponAvailableForPlan}
                currency={sale.currency}
              />
            </PageSection>

            {env.entitlementsEnabled && planVersionId && (
              <PageSection
                className="fadeIn"
                header={{
                  title: 'Entitlements',
                  subtitle: 'Grant feature access to subscribers of this subscription',
                }}
              >
                <SelectionGrantsEditor
                  selection={{
                    planVersionId,
                    addOnIds: state.addOns.map(a => a.addOnId),
                    extraProductIds,
                    removedProductIds,
                  }}
                  drafts={state.entitlements}
                  onChange={next => setState(prev => ({ ...prev, entitlements: next }))}
                />
              </PageSection>
            )}

            <div className="flex gap-2 justify-end">
              <Button
                type="submit"
                variant="primary"
                disabled={!isValid}
                title={!isValid ? validationErrors.join(', ') : undefined}
              >
                Next
              </Button>
            </div>
          </>
        )}
      </form>
    </Form>
  )
}

const schema = z.object({
  planVersionId: z.string(),
  customerId: z.string(),
})
