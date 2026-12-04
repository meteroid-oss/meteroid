import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Badge,
  Button,
  Form,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelDestructive,
  SidePanelFooter,
  SidePanelHeader,
  SwitchFormField,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { AlertTriangle } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useController, useWatch } from 'react-hook-form'
import { toast } from 'sonner'
import { z } from 'zod'

import { Slot, hasSlot } from '@/edition'
import { GrantChips, useGrantNames } from '@/features/offers/GrantChips'
import { GrantsField } from '@/features/offers/GrantsField'
import { grantChip, grantKinds, grantsFromProto } from '@/features/offers/grants'
import { toStartOfferInline } from '@/features/offers/offers'
import { entitlementCodes, useGate } from '@/hooks/useEntitlement'
import { useZodForm } from '@/hooks/useZodForm'
import { env } from '@/lib/env'
import { rpcErrorMessage } from '@/lib/rpcError'
import {
  getOffer,
  getPlanStartOffer,
  listOffers,
  setPlanStartOffer,
} from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { PlanTrial as PlanTrialModel, PlanType } from '@/rpc/api/plans/v1/models_pb'
import {
  getPlanOverview,
  getPlanWithVersion,
  listPlans,
} from '@/rpc/api/plans/v1/plans-PlansService_connectquery'

import { TrialTermsFields, useTrialPlans } from './TrialTermsFields'
import {
  ELIGIBILITY_LABELS,
  checkTrialTerms,
  toTrialForm,
  trialChips,
  trialTermsShape,
} from './trialTerms'

import type { TrialChip } from './trialTerms'
import type { GrantForm } from '@/features/offers/grants'
import type { PlanStartOffer as PlanStartOfferModel } from '@/rpc/api/offers/v1/offers_pb'

interface StartOfferProps {
  /** The panel's header, as the plan's card names it. */
  title: string
  description?: string
  trial?: PlanTrialModel
  startOffer?: PlanStartOfferModel
  currentPlanId: string
  planName: string
  planType: PlanType
  /** The version's currency: credit and fixed discounts start in it. */
  currency?: string
  readOnly: boolean
  /** Saved, removed or closed. */
  onDone: () => void
}

/**
 * The plan's start offer, the same on every version: saved at once, for subscriptions to come.
 * A medium side panel, its header and footer pinned.
 */
export const PlanStartOffer = (props: StartOfferProps) => {
  const [dirty, setDirty] = useState(false)
  return (
    <SidePanel open onOpenChange={open => !open && props.onDone()} size="md" dirty={dirty}>
      <SidePanelHeader title={props.title} description={props.description} />
      {props.readOnly ? (
        <StartOfferView {...props} />
      ) : (
        <StartOfferForm {...props} onDirtyChange={setDirty} />
      )}
    </SidePanel>
  )
}

export const TrialChips = ({ chips }: { chips: TrialChip[] }) => (
  <div className="flex flex-wrap gap-1.5">
    {chips.map(chip => (
      <Badge key={chip.label} variant={chip.tone} size="sm">
        {chip.label}
      </Badge>
    ))}
  </div>
)

/** Refreshes what reads a plan's trial and start offer once it is saved. */
export const useRefreshPlanTrial = () => {
  const queryClient = useQueryClient()
  const invalidate = (queryKey: readonly unknown[]) => queryClient.invalidateQueries({ queryKey })
  return () =>
    Promise.all([
      invalidate(createConnectQueryKey({ schema: getPlanOverview.parent, cardinality: undefined })),
      invalidate(createConnectQueryKey({ schema: getPlanWithVersion, cardinality: undefined })),
      invalidate(createConnectQueryKey({ schema: listPlans, cardinality: undefined })),
      invalidate(createConnectQueryKey({ schema: getPlanStartOffer, cardinality: undefined })),
      invalidate(createConnectQueryKey({ schema: listOffers, cardinality: undefined })),
      invalidate(createConnectQueryKey({ schema: getOffer, cardinality: undefined })),
    ])
}

const EligibilityRow = ({ label }: { label: string }) => (
  <div className="flex items-center justify-between gap-3 text-[13px]">
    <span className="text-muted-foreground">Who can get it</span>
    <span>{label}</span>
  </div>
)

const CatalogPart = ({ trial, startOffer, currentPlanId, readOnly, onDone }: StartOfferProps) =>
  hasSlot('planDetail.trial') ? (
    <Slot
      name="planDetail.trial"
      planId={currentPlanId}
      trial={trial}
      readOnly={readOnly}
      onDone={onDone}
    />
  ) : startOffer?.offer ? (
    <EligibilityRow label={ELIGIBILITY_LABELS[startOffer.offer.eligibility]} />
  ) : null

/** Its own trial's terms: the start offer's, else the plan's. */
const termsOf = ({ trial, startOffer }: Pick<StartOfferProps, 'trial' | 'startOffer'>) =>
  startOffer ? startOffer.offer?.trial : trial?.terms

const StartOfferView = (props: StartOfferProps) => {
  const { currentPlanId, planName: ownName, planType, startOffer } = props
  const { planName, optionName } = useTrialPlans(currentPlanId)
  const terms = termsOf(props)
  const grants = grantsFromProto(startOffer?.offer?.grants ?? [])
  const names = useGrantNames(grants)
  return (
    <>
      <SidePanelBody className="pt-5">
        <div className="space-y-4">
          {terms ? (
            <TrialChips
              chips={trialChips(toTrialForm(terms), {
                isFreePlan: planType === PlanType.FREE,
                planName,
                optionName,
                ownName,
              })}
            />
          ) : (
            <p className="text-sm text-muted-foreground">No trial</p>
          )}
          {grants.length > 0 && (
            <div className="space-y-1.5">
              <span className="text-xs text-muted-foreground">Also gives</span>
              <GrantChips chips={grants.map(grant => grantChip(grant, names))} />
            </div>
          )}
          <CatalogPart {...props} />
        </div>
      </SidePanelBody>
      <SidePanelFooter>
        <SidePanelCancel>Close</SidePanelCancel>
      </SidePanelFooter>
    </>
  )
}

const startOfferSchema = z
  .object({
    ...trialTermsShape,
    hasTrial: z.boolean(),
    grants: z.array(z.custom<GrantForm>()),
  })
  .superRefine((value, ctx) => {
    if (value.hasTrial) checkTrialTerms(value, ctx)
  })

const StartOfferForm = (props: StartOfferProps & { onDirtyChange: (dirty: boolean) => void }) => {
  const { startOffer, currentPlanId, planName: ownName, planType, currency, onDone } = props
  const refresh = useRefreshPlanTrial()
  const isFreePlan = planType === PlanType.FREE
  const { planName, optionName } = useTrialPlans(currentPlanId)
  const offers = useGate(entitlementCodes.OFFERS)
  const terms = termsOf(props)
  const offer = startOffer?.offer
  const methods = useZodForm({
    schema: startOfferSchema,
    defaultValues: {
      ...toTrialForm(terms),
      hasTrial: !!terms,
      grants: grantsFromProto(offer?.grants ?? []),
    },
    mode: 'onChange',
  })
  const dirty = methods.formState.isDirty
  useEffect(() => {
    props.onDirtyChange(dirty)
  }, [dirty]) // eslint-disable-line react-hooks/exhaustive-deps
  const [confirmingRemove, setConfirmingRemove] = useState(false)
  const values = useWatch({ control: methods.control })
  const grants = useController({ control: methods.control, name: 'grants' })
  const parsed = startOfferSchema.safeParse(values)
  const chips =
    parsed.success && parsed.data.hasTrial
      ? trialChips(parsed.data, { isFreePlan, planName, optionName, ownName })
      : undefined
  // A catalog offer, or one other plans name, is left as it is: saving gives this plan its own.
  const sharedWith = (startOffer?.planIds.length ?? 1) - 1
  const catalogOffer = offer?.standalone ? offer : undefined

  const mutation = useMutation(setPlanStartOffer, {
    onSuccess: async () => {
      await refresh()
      onDone()
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The start offer could not be saved')),
  })

  return (
    <Form {...methods}>
      <form
        onSubmit={methods.handleSubmit(form =>
          mutation.mutate({
            planId: currentPlanId,
            change: {
              case: 'inline',
              value: toStartOfferInline(form.hasTrial ? form : undefined, form.grants, isFreePlan),
            },
          })
        )}
        className="flex min-h-0 flex-1 flex-col"
      >
        <SidePanelBody className="pt-5">
          <div className="space-y-6">
            {(catalogOffer || sharedWith > 0) && (
              <div className="flex items-start gap-2 rounded-md border border-warning/40 bg-warning/10 px-3 py-2 text-xs">
                <AlertTriangle size={14} className="mt-px shrink-0 text-warning" />
                <span>
                  {catalogOffer
                    ? `Catalog offer ${catalogOffer.name}: saving gives this plan its own`
                    : `Offer ${offer?.name}, shared with ${sharedWith} other ${
                        sharedWith === 1 ? 'plan' : 'plans'
                      }: saving gives this plan its own`}
                </span>
              </div>
            )}

            <div className="space-y-4">
              <SwitchFormField
                control={methods.control}
                name="hasTrial"
                label={isFreePlan ? 'Reverse trial' : 'Trial'}
              />
              {values.hasTrial && (
                <>
                  {chips && <TrialChips chips={chips} />}
                  <TrialTermsFields
                    control={methods.control}
                    isFreePlan={isFreePlan}
                    currentPlanId={currentPlanId}
                  />
                </>
              )}
            </div>

            <div className="space-y-3">
              <h3 className="text-sm font-medium">Also gives</h3>
              <GrantsField
                value={grants.field.value}
                onChange={next => grants.field.onChange(next)}
                kinds={grantKinds({
                  addOns: offers !== 'hidden',
                  features: env.entitlementsEnabled,
                }).filter(kind => kind !== 'discount' || !isFreePlan)}
                lockedKinds={offers === 'locked' ? ['addOn'] : []}
                defaultCurrency={currency}
              />
            </div>

            <CatalogPart {...props} />
          </div>
        </SidePanelBody>
        <SidePanelFooter
          start={
            startOffer && (
              <SidePanelDestructive
                disabled={mutation.isPending}
                onClick={() => setConfirmingRemove(true)}
              >
                Remove start offer
              </SidePanelDestructive>
            )
          }
        >
          <SidePanelCancel />
          <Button
            type="submit"
            variant="primary"
            size="sm"
            data-panel-primary
            disabled={mutation.isPending || (!!startOffer && !dirty)}
          >
            {startOffer ? 'Save changes' : 'Add start offer'}
          </Button>
        </SidePanelFooter>
      </form>
      <AlertDialog open={confirmingRemove} onOpenChange={setConfirmingRemove}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Remove the start offer?</AlertDialogTitle>
            <AlertDialogDescription>
              New subscriptions to {ownName} start without a trial or grants. Subscriptions already
              started keep theirs.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Keep it</AlertDialogCancel>
            <Button
              variant="destructive"
              size="sm"
              onClick={() => {
                setConfirmingRemove(false)
                mutation.mutate({ planId: currentPlanId, change: { case: 'none', value: true } })
              }}
            >
              Remove
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Form>
  )
}
