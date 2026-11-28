import { skipToken } from '@connectrpc/connect-query'
import {
  DatePicker,
  GenericFormField,
  Hint,
  InputFormField,
  Label,
  RadioGroup,
  RadioGroupItem,
  Select,
  SelectContent,
  SelectFormField,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Switch,
  TextareaFormField,
} from '@md/ui'
import { addYears } from 'date-fns'
import { useMemo, useState } from 'react'
import { useFormContext, useWatch } from 'react-hook-form'

import { Slot, hasSlot } from '@/edition'
import { GrantChips, useGrantNames } from '@/features/offers/GrantChips'
import { grantChip, grantsFromProto } from '@/features/offers/grants'
import { useTrialPlans } from '@/features/plans/trial/TrialTermsFields'
import { THIS_PLAN } from '@/features/plans/trial/trialTerms'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import { DECIDE_AT_THE_END } from '@/features/quotes/quoteTrial'
import { PlanLockChip } from '@/features/settings/components/PlanLockChip'
import { entitlementCodes, useEntitlement } from '@/hooks/useEntitlement'
import { useQuery } from '@/lib/connectrpc'
import { formatDefaultNetTerms } from '@/lib/mapping/priceToSubscriptionFee'
import {
  getPlanStartOffer,
  listOffers,
} from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { TrialAtEnd_Kind } from '@/rpc/api/plans/v1/models_pb'

import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { TrialTerms } from '@/rpc/api/plans/v1/models_pb'
import type { ReactNode } from 'react'

export const PAYMENT_LABELS: Record<QuoteFormValues['payment_methods_type'], string> = {
  online: 'Online',
  bankTransfer: 'Bank transfer',
  external: 'External',
}

interface TermsSectionProps {
  planVersionId?: string
  planId?: string
  /** The plan's trial, copied into the quote when asked or when its offer is chosen: a quote signs
   * the trial it states. */
  trial?: TrialTerms
  trialingPlanName?: string
  hasOnlinePaymentProvider: boolean
  isLoadingProviders: boolean
  /** Start and end dates belong to one deal: a template has none. */
  hideDates?: boolean
}

/** How far after a fixed start the quick end dates fall. */
const END_PRESET_YEARS = [1, 2, 3]

/** A label and a control side by side under one heading: a choice, then its date if it has one. */
const ChoiceRow = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex flex-col @md:col-span-2">
    <span className="my-2 text-xs text-muted-foreground">{label}</span>
    <div className="grid grid-cols-1 gap-2 @md:grid-cols-2">{children}</div>
  </div>
)

/**
 * How the subscription comes about and when it runs. One question at a time: is it created when
 * the quote is signed or by hand afterwards; does it start then or on a set date; does it end.
 * An empty start date means "the day the subscription is created", which with automatic
 * creation is the day of signature: the choices say so instead of leaving a blank field.
 */
export const TermsSection = ({
  planVersionId,
  planId,
  trial,
  trialingPlanName,
  hasOnlinePaymentProvider,
  isLoadingProviders,
  hideDates = false,
}: TermsSectionProps) => {
  const { control, setValue, formState } = useFormContext<QuoteFormValues>()
  const trialDays = useWatch({ control, name: 'trial_duration' })
  const [offerMode = 'plan', offerId] = useWatch({ control, name: ['offer', 'offer_id'] })
  const catalogAvailable =
    useEntitlement(entitlementCodes.SUBSCRIPTION_PHASES) && hasSlot('quoteCreate.offer')
  const planStartOffer = useQuery(
    getPlanStartOffer,
    planId && offerMode === 'plan' ? { planId } : skipToken
  ).data?.startOffer?.offer
  // The picker's own query: what was picked is already loaded when its trial is copied.
  const catalogOffers = useQuery(
    listOffers,
    {},
    { enabled: catalogAvailable && offerMode === 'catalog' }
  ).data?.offers
  const planOfferGrants = useMemo(
    () => grantsFromProto(planStartOffer?.grants ?? []),
    [planStartOffer]
  )
  const grantNames = useGrantNames(planOfferGrants)
  const [createOnAcceptance, startDate, endDate] = useWatch({
    control,
    name: ['create_subscription_on_acceptance', 'start_date', 'end_date'],
  })
  const noProvider = !isLoadingProviders && !hasOnlinePaymentProvider
  const { featurePlans, planName } = useTrialPlans(planId)

  // "On a date" with no date picked yet is a choice the form values can't hold: kept here.
  const [startOnDate, setStartOnDate] = useState(() => Boolean(startDate))
  const [endOnDate, setEndOnDate] = useState(() => Boolean(endDate))
  // A date set from elsewhere (a restored draft, an applied template) shows as "On a date".
  if (startDate && !startOnDate) setStartOnDate(true)
  if (endDate && !endOnDate) setEndOnDate(true)

  const setField = (name: 'start_date' | 'end_date', value: Date | undefined) =>
    setValue(name, value, { shouldDirty: true, shouldValidate: true })

  const copyTrial = (terms: TrialTerms) => {
    setValue('trial_duration', terms.durationDays, { shouldDirty: true })
    setValue('trial_plan_id', terms.trialPlanId, { shouldDirty: true })
    setValue(
      'trial_end_action',
      terms.atEnd?.kind === TrialAtEnd_Kind.MANUAL ? 'manual' : 'convert',
      { shouldDirty: true }
    )
  }

  const chooseOfferMode = (mode: QuoteFormValues['offer']) => {
    setValue('offer', mode, { shouldDirty: true })
    if (mode !== 'catalog') {
      setValue('offer_id', undefined, { shouldDirty: true, shouldValidate: true })
    }
    if (mode === 'plan' && trial) copyTrial(trial)
  }

  const chooseCatalogOffer = (id?: string) => {
    setValue('offer_id', id, { shouldDirty: true, shouldValidate: true })
    const chosen = catalogOffers?.find(offer => offer.id === id)
    if (chosen?.trial) copyTrial(chosen.trial)
  }

  const createdLabel = createOnAcceptance ? 'On signature' : 'When you create it'
  const endPresets = startDate
    ? END_PRESET_YEARS.map(years => ({
        label: years === 1 ? '1 year after start' : `${years} years after start`,
        date: addYears(startDate, years),
      }))
    : undefined

  const trialDescription = trial
    ? `The plan's trial: ${trial.durationDays} days${trialingPlanName ? ` with "${trialingPlanName}" features` : ''}. The quote signs the trial it states, none when empty.`
    : 'The quote signs the trial it states, none when empty.'

  return (
    <EditorSection id="quote-terms" title="Subscription terms">
      <div className="grid grid-cols-1 gap-x-4 gap-y-2 @md:grid-cols-2">
        <GenericFormField
          control={control}
          layout="vertical"
          label="Subscription"
          name="create_subscription_on_acceptance"
          containerClassName="@md:col-span-2"
          labelTooltip={
            <Hint>
              Automatically: the subscription is created once every recipient has signed. Manually:
              you create it from the accepted quote yourself.
            </Hint>
          }
          render={({ field }) => (
            <Select
              value={field.value ? 'auto' : 'manual'}
              onValueChange={value => field.onChange(value === 'auto')}
            >
              <SelectTrigger>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="auto">Create automatically when signed</SelectItem>
                <SelectItem value="manual">Create manually afterwards</SelectItem>
              </SelectContent>
            </Select>
          )}
        />

        {!hideDates && (
          <>
            <ChoiceRow label="Starts">
              <Select
                value={startOnDate ? 'date' : 'created'}
                onValueChange={value => {
                  const onDate = value === 'date'
                  setStartOnDate(onDate)
                  if (!onDate) setField('start_date', undefined)
                }}
              >
                <SelectTrigger aria-label="When the subscription starts">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="created">{createdLabel}</SelectItem>
                  <SelectItem value="date">On a date</SelectItem>
                </SelectContent>
              </Select>
              {startOnDate && (
                <DatePicker
                  mode="single"
                  captionLayout="dropdown"
                  placeholder="Pick the start date"
                  date={startDate}
                  onSelect={date => setField('start_date', date)}
                  clearable={false}
                />
              )}
            </ChoiceRow>

            <ChoiceRow label="Ends">
              <Select
                value={endOnDate ? 'date' : 'never'}
                onValueChange={value => {
                  const onDate = value === 'date'
                  setEndOnDate(onDate)
                  if (!onDate) setField('end_date', undefined)
                }}
              >
                <SelectTrigger aria-label="When the subscription ends">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="never">No end date</SelectItem>
                  <SelectItem value="date">On a date</SelectItem>
                </SelectContent>
              </Select>
              {endOnDate && (
                <DatePicker
                  mode="single"
                  captionLayout="dropdown"
                  placeholder="Pick the end date"
                  date={endDate}
                  onSelect={date => setField('end_date', date)}
                  presets={endPresets}
                  clearable={false}
                />
              )}
            </ChoiceRow>
          </>
        )}

        <div className="flex flex-col gap-1.5">
          <GenericFormField
            control={control}
            layout="vertical"
            label="Start offer"
            name="offer"
            render={({ field }) => (
              <Select
                value={field.value ?? 'plan'}
                onValueChange={value => chooseOfferMode(value as QuoteFormValues['offer'])}
              >
                <SelectTrigger>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="plan">The plan&apos;s</SelectItem>
                  <SelectItem value="none">None</SelectItem>
                  <SelectItem value="catalog" disabled={!catalogAvailable}>
                    <span className="flex items-center gap-2">
                      Catalog offer
                      {!catalogAvailable && <PlanLockChip />}
                    </span>
                  </SelectItem>
                </SelectContent>
              </Select>
            )}
          />
          {offerMode === 'plan' && planId && (
            <GrantChips chips={planOfferGrants.map(grant => grantChip(grant, grantNames))} />
          )}
        </div>
        {offerMode === 'catalog' && planId && catalogAvailable ? (
          <div className="flex flex-col gap-1 pt-2">
            <Slot
              name="quoteCreate.offer"
              planId={planId}
              value={offerId}
              onChange={chooseCatalogOffer}
            />
            {formState.errors.offer_id && (
              <p className="text-xs text-destructive">{formState.errors.offer_id.message}</p>
            )}
          </div>
        ) : (
          <div className="hidden @md:block" />
        )}

        <div className="flex flex-col gap-1">
          <InputFormField
            name="trial_duration"
            label="Trial (days)"
            type="number"
            min={0}
            placeholder="None"
            control={control}
            labelTooltip={<Hint>{trialDescription}</Hint>}
            layout="vertical"
          />
          {planVersionId && trial && !trialDays && (
            <button
              type="button"
              className="self-start text-xs text-muted-foreground underline"
              onClick={() => copyTrial(trial)}
            >
              Use the plan&apos;s trial
            </button>
          )}
        </div>
        {Boolean(trialDays) && (
          <>
            <GenericFormField
              control={control}
              layout="vertical"
              label="Features of"
              name="trial_plan_id"
              render={({ field }) => {
                const saved = field.value
                const options =
                  saved && !featurePlans.some(plan => plan.value === saved)
                    ? [...featurePlans, { value: saved, label: planName(saved) ?? 'Saved plan' }]
                    : featurePlans
                return (
                  <Select
                    value={saved ?? THIS_PLAN}
                    onValueChange={value => field.onChange(value === THIS_PLAN ? undefined : value)}
                  >
                    <SelectTrigger>
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value={THIS_PLAN}>This plan</SelectItem>
                      {options.map(plan => (
                        <SelectItem key={plan.value} value={plan.value}>
                          {plan.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                )
              }}
            />
            <GenericFormField
              control={control}
              layout="vertical"
              label="At the end"
              name="trial_end_action"
              containerClassName="@md:col-span-2"
              render={({ field }) => (
                <RadioGroup
                  value={field.value ?? 'convert'}
                  onValueChange={field.onChange}
                  className="flex h-8 items-center gap-4"
                >
                  <div className="flex items-center space-x-2">
                    <RadioGroupItem value="convert" id="quote-trial-end-convert" />
                    <Label htmlFor="quote-trial-end-convert" className="cursor-pointer font-normal">
                      Convert
                    </Label>
                  </div>
                  <div className="flex items-center space-x-2">
                    <RadioGroupItem value="manual" id="quote-trial-end-manual" />
                    <Label htmlFor="quote-trial-end-manual" className="cursor-pointer font-normal">
                      {DECIDE_AT_THE_END}
                    </Label>
                  </div>
                </RadioGroup>
              )}
            />
          </>
        )}
        <InputFormField
          name="billing_day_anchor"
          label="Billing day"
          control={control}
          type="number"
          min={1}
          max={31}
          placeholder="Anniversary"
          layout="vertical"
        />
        <SelectFormField
          name="activation_condition"
          label="Activation"
          placeholder="Select when to activate"
          control={control}
          layout="vertical"
          labelTooltip={
            <Hint>
              When the created subscription becomes active: on its start date, once the customer
              completes checkout, or when you activate it.
            </Hint>
          }
        >
          <SelectItem value="ON_START">On start date</SelectItem>
          <SelectItem value="ON_CHECKOUT" disabled={noProvider}>
            On checkout{noProvider && ' (requires a payment provider)'}
          </SelectItem>
          <SelectItem value="MANUAL">Manual activation</SelectItem>
        </SelectFormField>
      </div>
    </EditorSection>
  )
}

interface PaymentSectionProps {
  netTermsDefault?: { netTerms: number; sellsCredit: boolean }
  hasOnlinePaymentProvider: boolean
  isLoadingProviders: boolean
}

/** How the customer pays and how the subscription's invoices go out. */
export const PaymentSection = ({
  netTermsDefault,
  hasOnlinePaymentProvider,
  isLoadingProviders,
}: PaymentSectionProps) => {
  const { control } = useFormContext<QuoteFormValues>()
  const [activationCondition, paymentMethodsType] = useWatch({
    control,
    name: ['activation_condition', 'payment_methods_type'],
  })

  const noProvider = !isLoadingProviders && !hasOnlinePaymentProvider
  const offlinePayment = paymentMethodsType === 'bankTransfer' || paymentMethodsType === 'external'
  const chargeDisabled = noProvider || offlinePayment

  return (
    <EditorSection id="quote-payment" title="Payment & invoicing">
      <div className="grid grid-cols-1 gap-x-4 gap-y-2 @md:grid-cols-2">
        <SelectFormField
          name="payment_methods_type"
          label="Payment methods"
          placeholder="Select payment method type"
          control={control}
          layout="vertical"
          labelTooltip={
            <Hint>
              Online: card and/or direct debit through your payment providers.
              <br />
              Bank transfer: invoices carry bank transfer instructions.
              <br />
              External: payment is collected outside Meteroid.
            </Hint>
          }
        >
          <SelectItem value="online">Online (card / direct debit)</SelectItem>
          <SelectItem value="bankTransfer" disabled={activationCondition === 'ON_CHECKOUT'}>
            Bank transfer
            {activationCondition === 'ON_CHECKOUT' && ' (unavailable with Checkout)'}
          </SelectItem>
          <SelectItem value="external" disabled={activationCondition === 'ON_CHECKOUT'}>
            External
            {activationCondition === 'ON_CHECKOUT' && ' (unavailable with Checkout)'}
          </SelectItem>
        </SelectFormField>
        <InputFormField
          name="net_terms"
          label="Net terms (days)"
          control={control}
          type="number"
          min={0}
          placeholder={netTermsDefault ? formatDefaultNetTerms(netTermsDefault) : undefined}
          labelTooltip={<Hint>0 is due on receipt. Empty applies the default.</Hint>}
          layout="vertical"
        />
      </div>

      <div className="flex flex-wrap items-center gap-x-6 gap-y-3">
        <GenericFormField
          control={control}
          name="auto_advance_invoices"
          render={({ field }) => (
            <div className="flex items-center gap-2">
              <Switch
                id="autoAdvanceInvoices"
                checked={field.value}
                onCheckedChange={field.onChange}
              />
              <Label htmlFor="autoAdvanceInvoices" className="text-sm font-normal">
                Auto-advance invoices
              </Label>
              <Hint>
                Finalize draft invoices automatically when generated. Disable to review and finalize
                them manually.
              </Hint>
            </div>
          )}
        />
        <GenericFormField
          control={control}
          name="charge_automatically"
          render={({ field }) => (
            <div className="flex items-center gap-2">
              <Switch
                id="chargeAutomatically"
                checked={field.value}
                onCheckedChange={field.onChange}
                disabled={chargeDisabled}
              />
              <Label
                htmlFor="chargeAutomatically"
                className={`text-sm font-normal ${chargeDisabled ? 'text-muted-foreground' : ''}`}
              >
                Charge automatically
              </Label>
              <Hint>
                {!hasOnlinePaymentProvider
                  ? 'Requires a card or direct debit payment provider on the invoicing entity.'
                  : offlinePayment
                    ? 'Not available with Bank transfer or External payment methods. Switch to Online to enable.'
                    : 'Try charging the customer when an invoice is finalized, if a payment method is configured.'}
              </Hint>
            </div>
          )}
        />
      </div>

      <TextareaFormField
        name="invoice_memo"
        label="Invoice memo"
        control={control}
        placeholder="Custom note for invoices"
        layout="vertical"
        rows={2}
      />
    </EditorSection>
  )
}
