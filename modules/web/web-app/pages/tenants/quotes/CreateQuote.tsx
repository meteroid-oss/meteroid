import { create } from '@bufbuild/protobuf'
import { Code, ConnectError } from '@connectrpc/connect'
import { createConnectQueryKey, skipToken, useMutation } from '@connectrpc/connect-query'
import { Alert, Button, Form } from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { ArrowLeft, CircleAlert } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { useNavigate, useSearchParams } from 'react-router'
import { toast } from 'sonner'

import { Slot, hasSlot, slotItems } from '@/edition'
import { scopeOptionsWithPending } from '@/features/billing/minimumCommitment'
import { SelectionGrantsEditor } from '@/features/entitlements/rows/DraftGrantsEditor'
import { draftsToSpecs } from '@/features/entitlements/rows/grantDraft'
import { addOnBilledPrice } from '@/features/pricing/lines/addOnPrice'
import { phaseBaseline } from '@/features/pricing/lines/baseline'
import { PERIOD_WORDS } from '@/features/pricing/lines/editorStyles'
import {
  DraftConflictBanner,
  DraftRestoreBanner,
  StaleQuoteBanner,
} from '@/features/quotes/editor/AutosaveBanners'
import { commitmentStep } from '@/features/quotes/editor/CommitmentMenu'
import { DetailsSection, ExpiryField } from '@/features/quotes/editor/DetailsSection'
import { DocumentSection } from '@/features/quotes/editor/DocumentSection'
import { EntitlementsBlock } from '@/features/quotes/editor/EntitlementsBlock'
import { InternalSection } from '@/features/quotes/editor/InternalSection'
import { LinesSection } from '@/features/quotes/editor/LinesSection'
import { QuoteEditorHeader } from '@/features/quotes/editor/QuoteEditorHeader'
import { QuoteEditorRail, QuoteFullPreview } from '@/features/quotes/editor/QuoteEditorRail'
import {
  IssueList,
  scrollToSection,
  useEditorIssues,
} from '@/features/quotes/editor/QuoteSectionNav'
import { QuoteEndSegment, QuoteStartSegment } from '@/features/quotes/editor/QuoteTimeline'
import { SignersSection } from '@/features/quotes/editor/SignersSection'
import { SubscribedForBlock } from '@/features/quotes/editor/SubscribedForBlock'
import { PaymentSection, SubscriptionCreationRow } from '@/features/quotes/editor/TermsSection'
import { buildCreateQuote, previewFormValues } from '@/features/quotes/editor/buildCreateQuote'
import { fromTemplatePayload, toTemplatePayload } from '@/features/quotes/editor/draftPayload'
import { QUOTE_STEPS, stepOfSection } from '@/features/quotes/editor/editorSections'
import { emptyExtras } from '@/features/quotes/editor/quoteExtras'
import {
  createQuoteSchema,
  prefilledRecipients,
  sendRecipientsIssue,
} from '@/features/quotes/editor/quoteFormSchema'
import { buildPreviewQuote, useQuotePreviewLines } from '@/features/quotes/editor/quotePreview'
import {
  emptySchedule,
  lengthWords,
  scheduleRules,
  wholeMonthsBetween,
} from '@/features/quotes/editor/quoteSchedule'
import {
  discountError,
  editorLines,
  newQuoteV2State,
  orderLines,
  v2Presence,
} from '@/features/quotes/editor/quoteV2'
import { useQuoteAutosave } from '@/features/quotes/editor/useQuoteAutosave'
import { useQuoteV2Gates } from '@/features/quotes/editor/useQuoteV2Gates'
import { QuoteFormSeed, emptyPriceComponentsState } from '@/features/quotes/quoteFormSeed'
import { optionCadences } from '@/features/quotes/quoteWording'
import { useCustomerResources, useResourceTypes } from '@/features/resources/hooks'
import { MetricsNotAttributed } from '@/features/subscriptions/SubscribedFor'
import { salesCadence } from '@/features/subscriptions/pricecomponents/ChargeDialogs'
import {
  PriceComponentsState,
  deriveFeeType,
  pricingConfigurationErrors,
  pricingTransitions,
} from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import {
  byPosition,
  chosenOption,
  inOption,
  optionHandle,
} from '@/features/subscriptions/pricecomponents/planOption'
import { useBasePath } from '@/hooks/useBasePath'
import { useCustomerOrDefaultCalendar } from '@/hooks/useCustomerCalendar'
import { entitlementCodes, useEntitlement, useGate, useListed } from '@/hooks/useEntitlement'
import { useTenant } from '@/hooks/useTenant'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { mapDatev2 } from '@/lib/mapping'
import { defaultNetTerms } from '@/lib/mapping/priceToSubscriptionFee'
import { addDaysToDay, customerToday } from '@/lib/utils/customerDay'
import { dayToPickerDate } from '@/lib/utils/date'
import { effectiveSubscriptionPrices } from '@/pages/tenants/subscription/create/state'
import { listEntityActivity } from '@/rpc/api/activity/v1/activity-ActivityService_connectquery'
import { listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { listCoupons } from '@/rpc/api/coupons/v1/coupons-CouponsService_connectquery'
import { ListCouponRequest_CouponFilter } from '@/rpc/api/coupons/v1/coupons_pb'
import { listCreditUnits } from '@/rpc/api/creditunits/v1/creditunits-CreditUnitsService_connectquery'
import { getCustomerById } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import {
  getInvoicingEntity,
  getInvoicingEntityProviders,
} from '@/rpc/api/invoicingentities/v1/invoicingentities-InvoicingEntitiesService_connectquery'
import { MinimumCommitment } from '@/rpc/api/plans/v1/models_pb'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { listPriceComponents } from '@/rpc/api/pricecomponents/v1/pricecomponents-PriceComponentsService_connectquery'
import { QuoteStatus } from '@/rpc/api/quotes/v1/models_pb'
import {
  createQuote,
  getQuote,
  listQuotes,
  updateQuote,
} from '@/rpc/api/quotes/v1/quotes-QuotesService_connectquery'
import { CreateQuoteRequestSchema, UpdateQuoteRequestSchema } from '@/rpc/api/quotes/v1/quotes_pb'
import { toMajor } from '@/utils/numbers'
import { useConfirmationModal } from 'providers/ConfirmationProvider'

import type { PhaseFigure, PlanTermSource } from '@/edition/types'
import type { GrantDraft } from '@/features/entitlements/rows/grantDraft'
import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { EditorCrumb } from '@/features/quotes/editor/QuoteEditorHeader'
import type { RailTab } from '@/features/quotes/editor/QuoteEditorRail'
import type {
  QuoteSectionId,
  QuoteStep,
  SectionIssue,
} from '@/features/quotes/editor/editorSections'
import type { QuoteExtras } from '@/features/quotes/editor/quoteExtras'
import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { QuoteScheduleState } from '@/features/quotes/editor/quoteSchedule'
import type { QuoteV2State } from '@/features/quotes/editor/quoteV2'
import type { QuoteDraft } from '@/rpc/api/quotes/v1/models_pb'
import type { ReactNode } from 'react'

const noDefaultTerm: PlanTermSource['useDefaultTerm'] = () => undefined

/** The editor working on a template: no deal fields, no drafts, saved by the template's page. */
export interface QuoteTemplateEditing {
  crumbs: EditorCrumb[]
  /** The field editing the template's name. */
  title: ReactNode
  /** The template's own fields, under the name. */
  details: ReactNode
  canSave: boolean
  isSaving: boolean
  /** Receives the editor state as a template payload, as "Save as template" encodes it. */
  onSave: (payload: unknown) => void
}

interface CreateQuoteProps {
  seed?: QuoteFormSeed
  editQuoteId?: string
  /** The edited quote's `updatedAt` when loaded ('' when never updated). */
  loadedUpdatedAt?: string
  /** The edited quote's status; a new quote is a draft. */
  status?: QuoteStatus
  template?: { sourceQuoteNumber: string; planOutdated: boolean }
  /** The autosaved draft this new quote resumes. */
  initialDraft?: QuoteDraft
  templateEditing?: QuoteTemplateEditing
}

export const CreateQuote = ({
  seed,
  editQuoteId,
  loadedUpdatedAt,
  status = QuoteStatus.DRAFT,
  template,
  initialDraft,
  templateEditing,
}: CreateQuoteProps = {}) => {
  const isTemplate = Boolean(templateEditing)
  const navigate = useNavigate()
  const confirmDiscard = useConfirmationModal()
  const basePath = useBasePath()
  const queryClient = useQueryClient()
  const isEdit = Boolean(editQuoteId)
  const [baselineUpdatedAt] = useState(loadedUpdatedAt)
  const [staleSave, setStaleSave] = useState(false)
  const forceSave = useRef(false)
  const [priceComponentsState, setPriceComponentsState] = useState<PriceComponentsState>(
    () => seed?.priceComponents ?? emptyPriceComponentsState()
  )

  const [selectedAddOns, setSelectedAddOns] = useState<AddOnSelection[]>(() => seed?.addOns ?? [])
  const [selectedCoupons, setSelectedCoupons] = useState<{ couponId: string }[]>(
    () => seed?.coupons ?? []
  )
  const [pendingEntitlements, setPendingEntitlements] = useState<GrantDraft[]>(
    () => seed?.pendingEntitlements ?? []
  )
  const { hasTypes, byId: typesById } = useResourceTypes()
  const [resourceId, setResourceId] = useState<string | undefined>(() => seed?.resourceId)
  const [v2, setV2] = useState<QuoteV2State>(() => seed?.v2 ?? newQuoteV2State())
  const [v2Present, setV2Present] = useState(() => v2Presence(v2))
  const v2Gates = useQuoteV2Gates(v2Present)
  // Sent with the quote; unset (a draft saved before) keeps the stored one.
  const [schedule, setSchedule] = useState<QuoteScheduleState | undefined>(() =>
    seed ? seed.schedule : emptySchedule()
  )
  // Remounts the schedule's fields when a snapshot replaces what they hold.
  const [scheduleKey, setScheduleKey] = useState(0)
  // The volume agreement, edited with the quote; an edited quote sends it only when changed.
  const [extras, setExtras] = useState<QuoteExtras>(() => seed?.extras ?? emptyExtras())
  const [storedExtras] = useState(() => (isEdit ? extras : undefined))
  const [termIssue, setTermIssue] = useState<string>()
  const rules = scheduleRules(schedule)

  // Collect product ids from in-flight (not-yet-persisted) extra and overridden price components.
  // Only components with an existing productId contribute — new-product refs have no id yet.
  const extraProductIds = useMemo(() => {
    const ids = new Set<string>()
    for (const c of priceComponentsState.components.extra) {
      if (c.productId) ids.add(c.productId)
    }
    for (const c of priceComponentsState.components.overridden) {
      if (c.productId) ids.add(c.productId)
    }
    return Array.from(ids)
  }, [priceComponentsState.components.extra, priceComponentsState.components.overridden])

  // Quote-level minimum override, applied at creation (bundled into the CreateQuote request).
  // Undefined = inherit the plan's term. Without the commitments module a new quote cannot carry
  // one (the server refuses it), while an edited quote keeps its own unchanged.
  const [minimumOverride, setMinimumOverride] = useState<MinimumCommitment | undefined>(() =>
    isEdit || hasSlot('quoteCreate.minimumCommitment') ? seed?.minimumCommitment : undefined
  )

  const createQuoteMutation = useMutation(createQuote, {
    onError: error => {
      toast.error(`Failed to create quote: ${error.message}`)
    },
  })

  const updateQuoteMutation = useMutation(updateQuote, {
    onSuccess: async response => {
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: getQuote.parent, cardinality: undefined }),
      })
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: listQuotes.parent, cardinality: undefined }),
      })
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: listEntityActivity, cardinality: undefined }),
      })
      if (response.quote?.quote?.status === QuoteStatus.PENDING) {
        toast.success(
          'Quote updated: its link shows the changes. Resend it to let the customer know.'
        )
      }
    },
    onError: error => {
      if (ConnectError.from(error).code !== Code.Aborted) {
        toast.error(`Failed to update quote: ${error.message}`)
      }
    },
  })

  const isSaving = createQuoteMutation.isPending || updateQuoteMutation.isPending
  const submitLabel = isEdit
    ? isSaving
      ? 'Saving…'
      : 'Save changes'
    : isSaving
      ? 'Creating…'
      : 'Create quote'

  const [searchParams, setSearchParams] = useSearchParams()

  const methods = useZodForm({
    schema: createQuoteSchema,
    defaultValues: seed?.values ?? {
      quote_number: '',
      customer_id: searchParams.get('customerId')?.trim() ?? '',
      plan_version_id: '',
      recipients: [{ name: '', email: '' }],
      activation_condition: 'ON_START',
      payment_methods_type: 'online',
      card_enabled: true,
      direct_debit_enabled: true,
      auto_advance_invoices: true,
      charge_automatically: true,
      create_subscription_on_acceptance: true,
    },
  })

  const multipleSigners = useGate(entitlementCodes.CPQ)
  const minimumListed = useListed(entitlementCodes.MINIMUM_COMMITMENTS)
  const contractEntitled = useEntitlement('contract_terms')
  const [customerId, planVersionId] = methods.watch(['customer_id', 'plan_version_id'])
  const { timeZone } = useCustomerOrDefaultCalendar(customerId || undefined)
  const useDefaultTerm = slotItems('plans.defaultTerm')[0]?.useDefaultTerm ?? noDefaultTerm
  const planTermMonths = useDefaultTerm(
    hasSlot('quoteCreate.term') ? planVersionId : undefined
  )?.termMonths

  // Component customizations reference the plan's components, so they don't survive a plan change.
  const [pricingPlanVersionId, setPricingPlanVersionId] = useState(planVersionId)
  if (pricingPlanVersionId !== planVersionId) {
    setPricingPlanVersionId(planVersionId)
    setPriceComponentsState(emptyPriceComponentsState())
  }

  const customerQuery = useQuery(
    getCustomerById,
    { id: customerId ?? '' },
    { enabled: Boolean(customerId) }
  )
  const { byId: resourcesById } = useCustomerResources(resourceId ? customerId : undefined)
  const warnNotAttributed = (codes: string[]) => {
    if (!codes.length) return
    const resource = resourceId ? resourcesById.get(resourceId) : undefined
    toast.warning(
      <MetricsNotAttributed
        codes={codes}
        type={resource ? typesById.get(resource.resourceTypeId) : undefined}
      />
    )
  }

  // A reopened quote or draft keeps the recipients it was saved with, none included.
  const [loadedCustomerId] = useState(() => seed?.values.customer_id || undefined)
  useEffect(() => {
    const recipients = prefilledRecipients(
      methods.getValues('recipients'),
      customerQuery.data?.customer,
      loadedCustomerId
    )
    if (recipients) methods.setValue('recipients', recipients)
  }, [customerQuery.data?.customer])

  const planQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: planVersionId ?? '' },
    { enabled: Boolean(planVersionId) }
  )

  // Fetch all plans for resolving trialing plan name

  // A plan that bills nothing has no currency: the customer's, else the tenant's (ADR-0028).
  const tenantCurrency = useTenant().tenant?.reportingCurrency
  const planCurrency = planQuery.data?.plan?.billsNothing
    ? customerId && customerQuery.isLoading
      ? undefined
      : customerQuery.data?.customer?.currency || tenantCurrency
    : planQuery.data?.plan?.version?.currency
  const planTrial = planQuery.data?.plan?.trial?.terms
  const planDefaultMinimum = planQuery.data?.plan?.version?.minimumCommitment

  const invoicingEntityQuery = useQuery(
    getInvoicingEntity,
    {
      id: customerQuery.data?.customer?.invoicingEntityId || '',
    },
    { enabled: Boolean(customerQuery.data?.customer?.invoicingEntityId) }
  )

  const creditUnitsQuery = useQuery(listCreditUnits, { includeArchived: true })
  const creditUnits = creditUnitsQuery.data?.units

  const priceComponentsQuery = useQuery(
    listPriceComponents,
    {
      planVersionId: planVersionId ?? '',
    },
    { enabled: Boolean(planVersionId) }
  )
  const rawPlanComponents = priceComponentsQuery.data?.components
  const planVersion = planQuery.data?.plan?.version
  const planOptions = useMemo(() => byPosition(planVersion?.options ?? []), [planVersion])
  const planOption = useMemo(
    () =>
      rawPlanComponents && planCurrency
        ? chosenOption(planOptions, rawPlanComponents, planCurrency, priceComponentsState.option)
        : undefined,
    [planOptions, rawPlanComponents, planCurrency, priceComponentsState.option]
  )
  // Every line, total and preview prices the plan as bought in the option shown.
  const planComponents = useMemo(
    () =>
      rawPlanComponents && planCurrency
        ? inOption(rawPlanComponents, planOption, planCurrency)
        : undefined,
    [rawPlanComponents, planOption, planCurrency]
  )
  const optionSent = planOption && optionHandle(planOption)
  // Seats start at one, as on a new subscription: a count to change, not one to fill in.
  useEffect(() => {
    if (!planComponents) return
    const unset = planComponents.filter(
      c =>
        deriveFeeType(c) === 'slot' &&
        priceComponentsState.components.parameterized.find(p => p.componentId === c.id)
          ?.initialSlotCount === undefined
    )
    if (unset.length)
      setPriceComponentsState(prev =>
        unset.reduce(
          (next, c) => pricingTransitions.updateConfiguration(next, c.id, { initialSlotCount: 1 }),
          prev
        )
      )
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [planComponents])
  const optionsByCadence = useMemo(
    () =>
      Boolean(
        rawPlanComponents &&
        planCurrency &&
        optionCadences(planOptions, rawPlanComponents, planCurrency)
      ),
    [planOptions, rawPlanComponents, planCurrency]
  )

  const removedProductIds = useMemo(() => {
    const removedSet = new Set(priceComponentsState.components.removed)
    return (planComponents ?? [])
      .filter(c => removedSet.has(c.id) && c.productId)
      .map(c => c.productId!)
  }, [priceComponentsState.components.removed, planComponents])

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

  const availableAddOns = addOnsQuery.data?.addOns || []
  const availableCoupons = couponsQuery.data?.coupons || []

  // Display only: unset terms are left to the server, which applies this same default.
  const planNetTerms = planQuery.data?.plan?.version?.netTerms
  const netTermsDefault =
    planCurrency && planNetTerms !== undefined && planComponents && addOnsQuery.data
      ? defaultNetTerms(
          effectiveSubscriptionPrices(
            planComponents,
            priceComponentsState.components,
            selectedAddOns.map(sel => {
              const addOn = availableAddOns.find(a => a.id === sel.addOnId)
              return addOn && addOnBilledPrice(addOn, sel, planCurrency)
            }),
            planCurrency
          ),
          planNetTerms
        )
      : undefined

  const invoicingEntityId = customerQuery.data?.customer?.invoicingEntityId
  const providersQuery = useQuery(
    getInvoicingEntityProviders,
    invoicingEntityId ? { id: invoicingEntityId } : skipToken
  )

  // A template has no customer, hence no invoicing entity to check: each quote checks its own.
  const hasOnlinePaymentProvider =
    isTemplate || !!providersQuery.data?.cardProvider || !!providersQuery.data?.directDebitProvider
  const isLoadingProviders = customerQuery.isLoading || providersQuery.isLoading

  const [activationCondition, paymentMethodsType, chargeAutomatically, startDate, endDate] =
    methods.watch([
      'activation_condition',
      'payment_methods_type',
      'charge_automatically',
      'start_date',
      'end_date',
    ])

  const { getValues, setValue, watch } = methods

  // A quote already sent keeps someone to sign it; a draft is saved without any.
  const recipientIssue =
    !isTemplate && status !== QuoteStatus.DRAFT
      ? sendRecipientsIssue(watch('recipients'))
      : undefined

  const orderedLines = orderLines(
    editorLines(planComponents ?? [], priceComponentsState, selectedAddOns, availableAddOns),
    v2.lineOrder
  )

  const pricingErrors = planComponents
    ? pricingConfigurationErrors(planComponents, priceComponentsState)
    : []
  const pricingValid = Boolean(planComponents) && pricingErrors.length === 0
  const hasDiscountError = orderedLines.some(l =>
    discountError(v2.lineDetails[l.key]?.discountPercent ?? '')
  )

  const getSnapshot = (): QuoteFormSeed => ({
    values: getValues(),
    priceComponents: priceComponentsState,
    addOns: selectedAddOns,
    coupons: selectedCoupons,
    minimumCommitment: minimumOverride,
    pendingEntitlements,
    v2,
    resourceId,
    schedule,
    extras,
  })

  const autosave = useQuoteAutosave({
    quoteId: editQuoteId,
    initialDraft,
    customerId,
    getSnapshot,
    getLabel: () =>
      [customerQuery.data?.customer?.name, getValues('quote_number')].filter(Boolean).join(' · '),
    onDraftChanged: id =>
      setSearchParams(
        params => {
          params.set('draft', id)
          return params
        },
        { replace: true }
      ),
    disabled: isTemplate,
  })
  const { touch } = autosave

  useEffect(() => {
    const subscription = watch((_, { type }) => {
      if (type === 'change') touch()
    })
    return () => subscription.unsubscribe()
  }, [watch, touch])

  const editorStateChanges = useRef(0)
  useEffect(() => {
    if (editorStateChanges.current++ > 0) touch()
  }, [
    priceComponentsState,
    selectedAddOns,
    selectedCoupons,
    minimumOverride,
    pendingEntitlements,
    v2,
    resourceId,
    schedule,
    extras,
    touch,
  ])

  const applySnapshot = (snapshot: QuoteFormSeed) => {
    methods.reset(snapshot.values)
    setPricingPlanVersionId(snapshot.values.plan_version_id ?? '')
    setPriceComponentsState(snapshot.priceComponents)
    setSelectedAddOns(snapshot.addOns)
    setSelectedCoupons(snapshot.coupons)
    setMinimumOverride(
      isEdit || hasSlot('quoteCreate.minimumCommitment') ? snapshot.minimumCommitment : undefined
    )
    setPendingEntitlements(snapshot.pendingEntitlements)
    setV2(snapshot.v2)
    setV2Present(v2Presence(snapshot.v2))
    setResourceId(snapshot.resourceId)
    setSchedule(snapshot.schedule)
    if (snapshot.extras) setExtras(snapshot.extras)
    setScheduleKey(key => key + 1)
  }

  const applyTemplate = (payload: unknown, applied: { id: string; expiresAfterDays?: number }) => {
    const snapshot = fromTemplatePayload(payload)
    if (!snapshot) {
      toast.error('This template could not be read')
      return
    }
    const current = getValues()
    applySnapshot({
      ...snapshot,
      values: {
        ...snapshot.values,
        customer_id: current.customer_id,
        recipients: current.recipients,
        quote_number: current.quote_number,
        start_date: undefined,
        billing_start_date: undefined,
        end_date: undefined,
        valid_until: undefined,
        expires_at:
          applied.expiresAfterDays !== undefined
            ? dayToPickerDate(addDaysToDay(customerToday(timeZone), applied.expiresAfterDays))
            : undefined,
      },
      v2: { ...snapshot.v2, templateId: applied.id, hubspotDealId: v2.hubspotDealId },
      resourceId,
      schedule,
      extras,
    })
  }

  const restoreOffer = () => {
    const snapshot = autosave.acceptOffer()
    if (snapshot) applySnapshot(snapshot)
  }

  const loadTheirVersion = () => {
    const snapshot = autosave.takeTheirs()
    if (snapshot) applySnapshot(snapshot)
  }

  // Auto-disable chargeAutomatically and reset activationCondition when no online provider
  useEffect(() => {
    if (!isLoadingProviders && !hasOnlinePaymentProvider) {
      const currentActivation = getValues('activation_condition')
      const currentCharge = getValues('charge_automatically')

      if (currentActivation === 'ON_CHECKOUT') {
        setValue('activation_condition', 'ON_START')
      }
      if (currentCharge) {
        setValue('charge_automatically', false)
      }
    }
  }, [hasOnlinePaymentProvider, isLoadingProviders, getValues, setValue])

  // Auto-set payment methods type to online when OnCheckout is selected
  useEffect(() => {
    if (activationCondition === 'ON_CHECKOUT' && paymentMethodsType !== 'online') {
      setValue('payment_methods_type', 'online')
    }
  }, [activationCondition, paymentMethodsType, setValue])

  // Auto-disable chargeAutomatically when Bank or External payment methods selected
  useEffect(() => {
    if (
      (paymentMethodsType === 'bankTransfer' || paymentMethodsType === 'external') &&
      chargeAutomatically
    ) {
      setValue('charge_automatically', false)
    }
  }, [paymentMethodsType, chargeAutomatically, setValue])

  const onSubmit = async (data: QuoteFormValues) => {
    try {
      if (!planCurrency) throw new Error('Currency is required')
      if (hasDiscountError) throw new Error('A line discount is above 0 and at most 100')
      if (recipientIssue) throw new Error(recipientIssue)
      if (termIssue) throw new Error(termIssue)
      if (phaseClash) throw new Error(phaseClash)

      const createQuoteData = buildCreateQuote({
        values: data,
        currency: planCurrency,
        option: optionSent,
        pricing: priceComponentsState,
        addOns: selectedAddOns,
        coupons: selectedCoupons,
        minimumOverride,
        v2,
        orderedLines,
        entitlements: draftsToSpecs(pendingEntitlements),
        resourceId,
        schedule,
        extras,
        storedExtras,
      })

      if (editQuoteId) {
        const force = forceSave.current
        forceSave.current = false
        try {
          const updated = await updateQuoteMutation.mutateAsync(
            create(UpdateQuoteRequestSchema, {
              id: editQuoteId,
              quote: createQuoteData,
              expectedUpdatedAt: force ? undefined : baselineUpdatedAt,
            })
          )
          warnNotAttributed(updated.metricsNotAttributed)
        } catch (error) {
          if (ConnectError.from(error).code === Code.Aborted) {
            setStaleSave(true)
            toast.warning(
              'Someone else saved this quote since you opened it: nothing was saved yet.'
            )
            return
          }
          throw error
        }
        void autosave.complete()
        navigate(`${basePath}/quotes/${editQuoteId}`)
      } else {
        const response = await createQuoteMutation.mutateAsync(
          create(CreateQuoteRequestSchema, { quote: createQuoteData })
        )
        warnNotAttributed(response.metricsNotAttributed)
        void autosave.complete()
        navigate(`${basePath}/quotes/${response.quote?.quote?.id}`)
      }
    } catch (error) {
      const message = error instanceof Error ? error.message : 'Unknown error'
      toast.error(`Failed to ${isEdit ? 'update' : 'create'} quote: ${message}`)
    }
  }

  const { previewLines, exampleAmountByKey } = useQuotePreviewLines({
    planComponents: planComponents ?? [],
    pricing: priceComponentsState,
    currency: planCurrency,
    creditUnits,
  })

  const buildPreview = (values: Partial<QuoteFormValues>) =>
    buildPreviewQuote({
      values,
      currency: planCurrency,
      lines: previewLines,
      orderedLines,
      v2,
      addOns: selectedAddOns,
      availableAddOns,
      coupons: selectedCoupons,
      availableCoupons,
      creditUnits,
      defaultNetTerms: netTermsDefault?.netTerms,
      customer: customerQuery.data?.customer,
      invoicingEntity: invoicingEntityQuery.data?.entity,
      schedule,
    })

  const buildTotalsRequest = (values: Partial<QuoteFormValues>) => {
    if (!planCurrency) return undefined
    try {
      return buildCreateQuote({
        values: previewFormValues(values),
        currency: planCurrency,
        option: optionSent,
        pricing: priceComponentsState,
        addOns: selectedAddOns,
        coupons: selectedCoupons,
        minimumOverride,
        v2,
        orderedLines,
        entitlements: [],
        schedule,
        extras: isTemplate ? undefined : extras,
        storedExtras,
      })
    } catch {
      return undefined
    }
  }

  const effectiveMinimum = minimumOverride ?? planDefaultMinimum
  const canPreview =
    (isTemplate || Boolean(customerId)) &&
    Boolean(planVersionId) &&
    pricingValid &&
    !priceComponentsQuery.isLoading
  // The last phase starts within the commitment, as on a subscription: past its end, it would
  // never bill.
  const lastPhaseStart = Math.max(0, ...(schedule?.phases ?? []).map(p => p.offsetMonths))
  const phaseClash =
    schedule?.term && lastPhaseStart > 0 && schedule.term.termMonths <= lastPhaseStart
      ? `The last phase starts after the commitment ends: make it longer than ${lengthWords(lastPhaseStart)}.`
      : undefined
  const canSave = templateEditing
    ? templateEditing.canSave && !templateEditing.isSaving
    : !isSaving &&
      Boolean(customerId) &&
      Boolean(planVersionId) &&
      pricingValid &&
      !recipientIssue &&
      !termIssue &&
      !phaseClash
  const save = templateEditing
    ? () => templateEditing.onSave(toTemplatePayload(getSnapshot()))
    : methods.handleSubmit(onSubmit)
  const saveLabel = templateEditing
    ? templateEditing.isSaving
      ? 'Saving…'
      : 'Save template'
    : submitLabel

  // A new quote starts from its customer: the rest of the form appears once one is chosen.
  // The rest of the form waits for the customer and the plan: it is priced from both.
  const awaitingCustomer = (!isTemplate && !customerId) || !planVersionId

  // The editor's step; every step can be opened at any time, the form keeps all of them.
  const [step, setStep] = useState<QuoteStep>(1)
  const changeStep = (next: QuoteStep) => {
    setStep(next)
    document.getElementById(EDITOR_SHELL_ID)?.scrollTo({ top: 0 })
  }
  // Another step's section exists once that step renders: switch, then scroll to it.
  const goToSection = (section: QuoteSectionId) => {
    setStep(stepOfSection(section))
    requestAnimationFrame(() => requestAnimationFrame(() => scrollToSection(section)))
  }

  // The panel's tab: the summary while dealing, the document's preview after.
  const [railTab, setRailTab] = useState<RailTab>('summary')
  useEffect(() => {
    setRailTab(step === 1 ? 'summary' : 'preview')
  }, [step])
  const [phaseFigures, setPhaseFigures] = useState<PhaseFigure[]>()

  // The live document beside the form; on narrow windows the form gets the room.
  const [sidePreview, setSidePreview] = useState(
    () => typeof window === 'undefined' || window.innerWidth >= 1280
  )

  // The preview is a history entry, so the browser's Back returns to the form.
  const previewPushed = useRef(false)
  const previewMode = searchParams.get('preview') === '1' && canPreview
  const openPreview = () => {
    previewPushed.current = true
    setSearchParams(params => {
      params.set('preview', '1')
      return params
    })
  }
  const closePreview = () => {
    if (previewPushed.current) {
      previewPushed.current = false
      navigate(-1)
    } else {
      setSearchParams(
        params => {
          params.delete('preview')
          return params
        },
        { replace: true }
      )
    }
  }

  const totalsBlockedReason =
    !customerId || !planVersionId
      ? 'Needs a customer and a plan'
      : planComponents && !pricingValid
        ? 'Pricing incomplete'
        : hasDiscountError
          ? 'Invalid line discount'
          : undefined
  const totalsLoading = !planCurrency || !planComponents

  if (previewMode) {
    const values = methods.getValues()

    return (
      <EditorShell>
        <header className="sticky top-0 z-10 flex h-12 shrink-0 items-center gap-3 border-b border-border bg-background px-3">
          <Button type="button" variant="ghost" size="sm" hasIcon onClick={closePreview}>
            <ArrowLeft className="h-4 w-4" />
            Back to edit
          </Button>
          <span aria-hidden className="h-4 w-px shrink-0 bg-border" />
          <h1 className="flex-1 text-[13px] font-medium">Preview as customer</h1>
          <Button type="button" size="sm" onClick={() => void save()} disabled={!canSave}>
            {saveLabel}
          </Button>
        </header>
        <div className="flex-1 bg-card px-6 py-10">
          <div className="mx-auto max-w-[816px]">
            <QuoteFullPreview
              preview={buildPreview(values)}
              totalsRequest={
                totalsBlockedReason || totalsLoading ? undefined : buildTotalsRequest(values)
              }
              quoteId={editQuoteId}
              minimumCommitment={effectiveMinimum}
            />
          </div>
        </div>
      </EditorShell>
    )
  }

  const planName = planQuery.data?.plan?.plan?.name

  const editorIssues: SectionIssue[] = [
    ...pricingErrors.map(message => ({ section: 'quote-lines' as const, message })),
    ...(hasDiscountError
      ? [{ section: 'quote-lines' as const, message: 'A line discount is above 0 and at most 100' }]
      : []),
    ...(recipientIssue ? [{ section: 'quote-signers' as const, message: recipientIssue }] : []),
    ...(termIssue ? [{ section: 'quote-terms' as const, message: `Terms: ${termIssue}` }] : []),
    ...(phaseClash ? [{ section: 'quote-lines' as const, message: phaseClash }] : []),
  ]

  // When the subscription starts and ends: one control in the pricing's header (a template has
  // no dates; it asks when it becomes active with the billing).
  const timelineStart = isTemplate ? undefined : (
    <QuoteStartSegment
      checkoutAvailable={hasOnlinePaymentProvider && paymentMethodsType === 'online'}
    />
  )
  // The commitment, chosen at the end of the timeline: the plan's length marked, lengths that end
  // every fee's billing period.
  const quoteTrialDays = Number(methods.watch('trial_duration')) || 0
  const endSegment = (min?: number) =>
    isTemplate ? undefined : (
      <QuoteEndSegment
        schedule={schedule ?? emptySchedule()}
        onScheduleChange={setSchedule}
        contractAvailable={contractEntitled && hasSlot('quoteCreate.term')}
        planMonths={planTermMonths}
        step={commitmentStep(planComponents)}
        min={min}
        trialDays={quoteTrialDays}
      />
    )
  const timelineEnd = endSegment()
  const timeline =
    timelineStart && timelineEnd ? (
      <SpanFrame>
        {timelineStart}
        <span aria-hidden className="flex items-center px-2 text-muted-foreground">
          →
        </span>
        {timelineEnd}
      </SpanFrame>
    ) : undefined

  // The Document's pricing card: what it reads from the Deal.
  const phaseCount = schedule?.phases.filter(p => p.offsetMonths > 0).length ?? 0
  const pricingSummary = [
    `${orderedLines.length} ${orderedLines.length === 1 ? 'line' : 'lines'}`,
    phaseCount ? `${phaseCount + 1} phases` : undefined,
    schedule?.term ? 'the terms' : undefined,
  ]
    .filter(Boolean)
    .join(', ')
    .replace(/, ([^,]*)$/, ', and $1')

  const minimumCommitmentField =
    planVersionId &&
    (customerId || isTemplate) &&
    planCurrency &&
    minimumListed &&
    hasSlot('quoteCreate.minimumCommitment')
      ? // Its "+ Minimum" goes beside "+ Discount", as on a new subscription.
        (addTarget: HTMLElement | null) => (
          <Slot
            name="quoteCreate.minimumCommitment"
            addTarget={addTarget}
            period={PERIOD_WORDS[salesCadence(planComponents ?? [])]}
            currency={planCurrency}
            planName={planQuery.data?.plan?.plan?.name}
            allowPending
            components={scopeOptionsWithPending([
              ...(planComponents ?? []).filter(
                c => !priceComponentsState.components.removed.includes(c.id)
              ),
              ...priceComponentsState.components.extra.map(e => ({
                name: e.name,
                productId: e.productId,
              })),
            ])}
            planDefault={planDefaultMinimum}
            override={minimumOverride}
            dropped={false}
            allowDrop={false}
            onChange={({ override }) => setMinimumOverride(override)}
          />
        )
      : undefined

  return (
    <Form {...methods}>
      {/* Saving is the header's explicit action only: an untyped button or Enter never submits. */}
      <form onSubmit={e => e.preventDefault()} className="contents">
        <EditorShell>
          <QuoteEditorHeader
            crumbs={
              templateEditing
                ? templateEditing.crumbs
                : [
                    { label: 'Quotes', to: `${basePath}/quotes` },
                    editQuoteId
                      ? { label: 'Edit quote', to: `${basePath}/quotes/${editQuoteId}` }
                      : { label: 'New quote' },
                  ]
            }
            title={templateEditing?.title}
            status={templateEditing ? undefined : status}
            autosaveStatus={templateEditing ? undefined : autosave.status}
            templates={
              templateEditing ? undefined : (
                <Slot
                  name="quoteCreate.templates"
                  part="host"
                  snapshot={() => toTemplatePayload(getSnapshot())}
                  apply={applyTemplate}
                  isEdit={isEdit}
                />
              )
            }
            templatesMenu={
              templateEditing || !hasSlot('quoteCreate.templates') ? undefined : (
                <Slot
                  name="quoteCreate.templates"
                  part="menu"
                  snapshot={() => toTemplatePayload(getSnapshot())}
                  apply={applyTemplate}
                  isEdit={isEdit}
                />
              )
            }
            previewOpen={sidePreview}
            onTogglePreview={() => setSidePreview(open => !open)}
            onPreview={openPreview}
            previewDisabled={!canPreview}
            template={isTemplate}
            editorIssues={editorIssues}
            step={step}
            onStepChange={changeStep}
            stepsLocked={awaitingCustomer}
            onDiscard={
              templateEditing
                ? undefined
                : () =>
                    confirmDiscard(
                      () => {
                        // The draft's own clean-up (as after saving): autosave stops, and the
                        // draft is removed here and on the server.
                        void autosave
                          .complete()
                          .then(() =>
                            navigate(
                              editQuoteId
                                ? `${basePath}/quotes/${editQuoteId}`
                                : `${basePath}/quotes`
                            )
                          )
                      },
                      {
                        header: 'Discard this draft?',
                        message: editQuoteId
                          ? 'Your unsaved changes are removed. The saved quote stays as it is.'
                          : 'The quote is not saved, and its draft is removed.',
                      },
                      { buttonLabel: 'Discard draft', danger: true }
                    )
            }
          />

          <div className="flex flex-1 items-start">
            <div className="@container min-w-0 flex-1 px-4 sm:px-[max(16px,3vw)]">
              {/* The form column: 720px at most, centred beside the panel. */}
              <div className="mx-auto flex w-full max-w-[720px] flex-col">
                {(templateEditing?.details ||
                  template ||
                  (staleSave && editQuoteId) ||
                  autosave.conflict ||
                  autosave.offer) && (
                  <div className="flex flex-col gap-3 pt-6">
                    {templateEditing?.details}
                    {template && (
                      <p className="text-xs text-muted-foreground">
                        Based on quote {template.sourceQuoteNumber}
                      </p>
                    )}
                    {staleSave && editQuoteId && (
                      <StaleQuoteBanner
                        savedVersionHref={`${basePath}/quotes/${editQuoteId}`}
                        onOverwrite={() => {
                          forceSave.current = true
                          setStaleSave(false)
                          void save()
                        }}
                      />
                    )}
                    {autosave.conflict && (
                      <DraftConflictBanner
                        draft={autosave.conflict}
                        onLoadTheirs={loadTheirVersion}
                        onKeepMine={autosave.keepMine}
                      />
                    )}
                    {autosave.offer && (
                      <DraftRestoreBanner
                        offer={autosave.offer}
                        onRestore={restoreOffer}
                        onDiscard={() => void autosave.discardOffer()}
                      />
                    )}
                    {template?.planOutdated && (
                      <Alert variant="warning">
                        The plan of quote {template.sourceQuoteNumber} has a newer version, so its
                        pricing could not be reused. Select a plan to configure pricing.
                      </Alert>
                    )}
                  </div>
                )}

                {/* Step 1 · Details: who the quote is for, what it sells and at what
                    price (the lines once the customer is chosen). */}
                {step === 1 && (
                  <>
                    <DetailsSection
                      currency={planCurrency}
                      dealFields={!isTemplate}
                      customerOnly={!isTemplate && !customerId}
                      planOptions={planOptions}
                      planOption={planOption}
                      optionsByCadence={optionsByCadence}
                      onOptionChange={handle =>
                        setPriceComponentsState(prev =>
                          pricingTransitions.changeOption(prev, handle)
                        )
                      }
                    />
                    {!awaitingCustomer && (
                      <>
                        <LinesSection
                          customerId={customerId}
                          planVersionId={planVersionId}
                          currency={planCurrency}
                          planComponents={planComponents}
                          pricing={priceComponentsState}
                          setPricing={setPriceComponentsState}
                          pricingErrors={pricingErrors}
                          lines={orderedLines}
                          addOns={selectedAddOns}
                          setAddOns={setSelectedAddOns}
                          availableAddOns={availableAddOns}
                          coupons={selectedCoupons}
                          setCoupons={setSelectedCoupons}
                          availableCoupons={availableCoupons}
                          planId={planQuery.data?.plan?.plan?.id}
                          planName={planName}
                          planTrial={planTrial}
                          timeline={timeline}
                          priceSchedule={
                            !isTemplate && hasSlot('quoteCreate.priceSchedule')
                              ? startTargets => (
                                  <Slot
                                    key={`schedule-${scheduleKey}`}
                                    name="quoteCreate.priceSchedule"
                                    quoteId={editQuoteId}
                                    planVersionId={planVersionId}
                                    currency={planCurrency}
                                    customerId={customerId}
                                    option={optionSent}
                                    startDate={startDate ? mapDatev2(startDate) : undefined}
                                    value={schedule ?? emptySchedule()}
                                    baseline={
                                      planComponents &&
                                      phaseBaseline(
                                        planComponents,
                                        priceComponentsState,
                                        selectedAddOns,
                                        availableAddOns,
                                        setPriceComponentsState,
                                        Object.fromEntries(
                                          Object.entries(v2.lineDetails).flatMap(([key, line]) =>
                                            line.discountPercent.trim()
                                              ? [[key, line.discountPercent.trim()]]
                                              : []
                                          )
                                        )
                                      )
                                    }
                                    startTargets={startTargets}
                                    startControl={timelineStart}
                                    endControl={timelineEnd}
                                    renderLastEnd={endSegment}
                                    commitmentMonths={schedule?.term?.termMonths}
                                    onChange={setSchedule}
                                    onFigures={setPhaseFigures}
                                  />
                                )
                              : undefined
                          }
                          exampleAmountByKey={exampleAmountByKey}
                          v2={v2}
                          setV2={setV2}
                          lineEditing={v2Gates.lineEditing}
                          minimumCommitment={minimumCommitmentField}
                          requireCustomer={!isTemplate}
                          buildTotalsRequest={isTemplate ? undefined : buildTotalsRequest}
                          totalsBlockedReason={totalsBlockedReason}
                          totalsLoading={totalsLoading}
                          quoteId={editQuoteId}
                        />

                        {env.entitlementsEnabled && planVersionId && !isEdit && (
                          <EntitlementsBlock
                            selection={{
                              planVersionId,
                              addOnIds: selectedAddOns.map(a => a.addOnId),
                              extraProductIds,
                            }}
                          >
                            {/* The features the deal grants on top: added here, with what the
                                plan gives, not under the pricing. */}
                            {addTarget => (
                              <SelectionGrantsEditor
                                selection={{
                                  planVersionId,
                                  addOnIds: selectedAddOns.map(a => a.addOnId),
                                  extraProductIds,
                                  removedProductIds,
                                }}
                                drafts={pendingEntitlements}
                                onChange={setPendingEntitlements}
                                inline
                                addLabel="Add entitlement"
                                islandAddTarget={addTarget}
                              />
                            )}
                          </EntitlementsBlock>
                        )}

                        {/* A fixed fee is read in the currency once: mounted when it is known. */}
                        {!isTemplate &&
                          planCurrency &&
                          (hasSlot('quoteCreate.term') ||
                            hasSlot('quoteCreate.volumeAgreement')) && (
                            // Hidden while both slots draw nothing (no commitment yet, no agreement):
                            // otherwise its rule and padding show under Entitlements on their own.
                            <div className="border-b-[0.5px] border-foreground/13 py-8 empty:hidden">
                              <Slot
                                key={[
                                  'term',
                                  scheduleKey,
                                  planCurrency,
                                  schedule?.term?.termMonths ?? 0,
                                ].join('-')}
                                name="quoteCreate.term"
                                quoteId={editQuoteId}
                                value={schedule ?? emptySchedule()}
                                onChange={setSchedule}
                                onIssue={setTermIssue}
                                suggestedMonths={wholeMonthsBetween(startDate, endDate)}
                                currency={planCurrency}
                                prefillFrom={isEdit ? undefined : planVersionId}
                              />
                              <Slot
                                key={`agreement-${scheduleKey}`}
                                name="quoteCreate.volumeAgreement"
                                currency={planCurrency}
                                value={extras.agreementId}
                                onChange={agreementId =>
                                  setExtras(prev => ({ ...prev, agreementId }))
                                }
                              />
                            </div>
                          )}

                        {planVersionId && customerId && !isEdit && hasTypes && (
                          <SubscribedForBlock
                            customerId={customerId}
                            planName={planName}
                            soldForTypeId={planQuery.data?.plan?.plan?.soldForResourceTypeId}
                            value={resourceId}
                            onChange={setResourceId}
                          />
                        )}

                        <PaymentSection
                          netTermsDefault={netTermsDefault}
                          hasOnlinePaymentProvider={hasOnlinePaymentProvider}
                          isLoadingProviders={isLoadingProviders}
                          rules={rules}
                          // A template has no timeline: when it becomes active is asked here.
                          withActivation={isTemplate}
                          currency={planCurrency}
                        />
                      </>
                    )}
                  </>
                )}

                {/* Step 2 · Document: what the customer reads and signs. */}
                {step === 2 && !awaitingCustomer && (
                  <DocumentSection
                    sections={v2.sections}
                    attachments={v2.attachments}
                    setV2={setV2}
                    displayOptions={
                      v2Gates.lineEditing === 'hidden' ? undefined : v2.displayOptions
                    }
                    lineEditing={v2Gates.lineEditing === 'open'}
                    pricingSummary={pricingSummary}
                    onEditPricing={() => changeStep(1)}
                  />
                )}

                {/* Step 3 · Send: who signs and how it reaches them, what happens once signed,
                    and what still blocks saving. */}
                {step === 3 && !awaitingCustomer && (
                  <>
                    <SignersSection
                      v2={v2}
                      setV2={setV2}
                      allowMultipleRecipients={multipleSigners}
                      allowVerified={v2Gates.verified}
                      allowCountersigners={v2Gates.countersigners}
                      allowCustomerActions={v2Gates.customerActions}
                      onRecipientsChange={touch}
                      dealFields={!isTemplate}
                      afterSigning={<SubscriptionCreationRow />}
                      expiry={isTemplate ? undefined : <ExpiryField />}
                      after={
                        <>
                          {!isTemplate && (
                            <InternalSection
                              hubspotDealId={v2.hubspotDealId}
                              setV2={setV2}
                              allowHubspot={v2Gates.hubspot}
                            />
                          )}
                          {!isTemplate && (
                            <BeforeSaving editorIssues={editorIssues} onSelect={goToSection} />
                          )}
                        </>
                      }
                    />
                  </>
                )}

                {!awaitingCustomer && (
                  <StepFooter
                    step={step}
                    onStepChange={changeStep}
                    editorIssues={editorIssues}
                    template={isTemplate}
                    onSelectIssue={goToSection}
                    onSave={() => void save()}
                    saveDisabled={!canSave}
                    saveLabel={saveLabel}
                  />
                )}
              </div>
            </div>

            {sidePreview && (
              <aside
                aria-label="Live preview"
                // A third of the window (460px at least), held under the top bar.
                className="sticky top-12 hidden h-[calc(100dvh-3rem)] w-[max(460px,33.333vw)] shrink-0 flex-col gap-5 overflow-y-auto border-l border-border bg-[hsl(240_4.8%_97.6%)] px-10 py-7 lg:flex dark:bg-black/[0.18]"
              >
                <QuoteEditorRail
                  buildPreview={buildPreview}
                  buildTotalsRequest={buildTotalsRequest}
                  totalsBlockedReason={totalsBlockedReason}
                  totalsLoading={totalsLoading}
                  minimumCommitment={effectiveMinimum}
                  canOpenPreview={canPreview}
                  onOpenPreview={openPreview}
                  withTotals={!isTemplate}
                  quoteId={editQuoteId}
                  tab={railTab}
                  onTabChange={setRailTab}
                  figures={phaseFigures}
                  firstMinimum={
                    effectiveMinimum && planCurrency
                      ? Number(
                          toMajor(BigInt(effectiveMinimum.amountSubunit.toString()), planCurrency)
                        )
                      : 0
                  }
                />
              </aside>
            )}
          </div>
        </EditorShell>
      </form>
    </Form>
  )
}

/**
 * The editor over the whole window, above the app's navigation, as a page of its own. The window
 * scrolls as one; the top bar sticks, and so does the preview beside the form.
 */
const EditorShell = ({ children }: { children: ReactNode }) => (
  <div
    id={EDITOR_SHELL_ID}
    className="fixed inset-0 z-40 flex flex-col overflow-y-auto bg-background text-[13px]"
  >
    {children}
  </div>
)

const EDITOR_SHELL_ID = 'quote-editor'

/**
 * Under a step, held to the bottom of the window: back to the one before, what this step still
 * needs (each taking you to its field), and on to the next; the last step saves the quote.
 */
const StepFooter = ({
  step,
  onStepChange,
  onSave,
  saveDisabled,
  saveLabel,
  editorIssues,
  template,
  onSelectIssue,
}: {
  step: QuoteStep
  onStepChange: (step: QuoteStep) => void
  onSave: () => void
  saveDisabled: boolean
  saveLabel: string
  editorIssues: SectionIssue[]
  template: boolean
  onSelectIssue: (section: QuoteSectionId) => void
}) => {
  const index = QUOTE_STEPS.findIndex(s => s.id === step)
  const previous = QUOTE_STEPS[index - 1]
  const next = QUOTE_STEPS[index + 1]
  const stepIssues = useEditorIssues(editorIssues, template).filter(
    issue => stepOfSection(issue.section) === step
  )
  const first = stepIssues[0]

  return (
    // Over the last section's bottom rule (-mt-px), so the two lines read as one; held at the
    // bottom of the window while the step scrolls, so Back and the step's one action are in reach.
    <div className="sticky bottom-0 z-20 -mt-px flex items-center gap-3 border-t-[0.5px] border-foreground/13 bg-background py-3">
      {previous ? (
        <Button
          type="button"
          variant="secondary"
          size="sm"
          onClick={() => onStepChange(previous.id)}
        >
          Back
        </Button>
      ) : (
        <span />
      )}
      <div className="flex min-w-0 flex-1 justify-center">
        {first && (
          <button
            type="button"
            onClick={() => onSelectIssue(first.section)}
            className="flex min-w-0 items-center gap-1.5 text-[13px] text-foreground/80 hover:text-foreground"
          >
            <CircleAlert className="size-3.5 shrink-0 text-warning" aria-hidden />
            <span className="truncate">{first.message}</span>
            {stepIssues.length > 1 && (
              <span className="shrink-0 text-muted-foreground">
                · {stepIssues.length - 1} more in this step
              </span>
            )}
          </button>
        )}
      </div>
      {next ? (
        <Button type="button" variant="primary" size="sm" onClick={() => onStepChange(next.id)}>
          {QUOTE_STEPS[index].next}
        </Button>
      ) : (
        <Button type="button" variant="primary" size="sm" onClick={onSave} disabled={saveDisabled}>
          {saveLabel}
        </Button>
      )}
    </div>
  )
}

/** The last step's checklist: what still blocks saving, or that the quote is ready. */
const BeforeSaving = ({
  editorIssues,
  onSelect,
}: {
  editorIssues: SectionIssue[]
  onSelect: (section: QuoteSectionId) => void
}) => {
  const issues = useEditorIssues(editorIssues, false)
  // Nothing to say once it can be sent; else what blocks it, each taking you to its field.
  if (issues.length === 0) return null
  return (
    <div
      id="quote-before-saving"
      className="flex flex-col gap-2 rounded-lg bg-warning/[0.12] px-3 py-2.5 text-[12.5px] text-warning"
    >
      <span>Before it can be sent:</span>
      <IssueList issues={issues} onSelect={onSelect} />
    </div>
  )
}

/** The timeline's frame, where no price schedule draws it: segments split by hairlines. */
const SpanFrame = ({ children }: { children: ReactNode }) => (
  <div className="inline-flex h-7 items-stretch overflow-hidden rounded-md border-[0.5px] border-foreground/12 bg-foreground/[0.03] text-xs [&>*+*]:border-l-[0.5px] [&>*+*]:border-foreground/12">
    {children}
  </div>
)
