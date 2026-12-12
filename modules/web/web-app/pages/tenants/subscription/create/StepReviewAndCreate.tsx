import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import { Alert, AlertDescription, Skeleton, cn } from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { Button } from '@ui/components'
import { addDays, addMonths, differenceInCalendarDays, format } from 'date-fns'
import { useAtomValue } from 'jotai'
import { useNavigate } from 'react-router'
import { useWizard } from 'react-use-wizard'
import { toast } from 'sonner'

import { productGroups } from '@/features/entitlements/productGroups'
import { grantValueText } from '@/features/entitlements/rows/grantDisplay'
import { draftsToSpecs } from '@/features/entitlements/rows/grantDraft'
import { CONTAINER, SECTION_TITLE } from '@/features/pricing/lines/editorStyles'
import { billingDayLabel } from '@/features/quotes/editor/quoteLabels'
import { termWords } from '@/features/quotes/editor/quoteSchedule'
import { SubscribedForSummary } from '@/features/subscriptions/SubscribedFor'
import { phaseInvoicedText } from '@/features/subscriptions/phaseInvoiced'
import { useBasePath } from '@/hooks/useBasePath'
import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { rpcErrorMessage } from '@/lib/rpcError'
import {
  useDefaultNetTerms,
  useSaleCharges,
} from '@/pages/tenants/subscription/create/BillingConfiguration'
import { createSubscriptionAtom, phaseFiguresAtom } from '@/pages/tenants/subscription/create/state'
import {
  startOfferIssue,
  trialRefusal,
  trialReviewNote,
} from '@/pages/tenants/subscription/create/trial'
import { useSubscriptionSale } from '@/pages/tenants/subscription/create/useSubscriptionSale'
import { getCustomerById } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { LineItemKind } from '@/rpc/api/invoices/v1/models_pb'
import { PlanType } from '@/rpc/api/plans/v1/models_pb'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'
import {
  createSubscription,
  listSubscriptions,
} from '@/rpc/api/subscriptions/v1/subscriptions-SubscriptionsService_connectquery'
import { formatCurrency, formatMajor } from '@/utils/numbers'

import { StepActions } from './SubscriptionEditor'
import { firstMinimum, minimumsOf } from './SubscriptionSummary'
import { useSubscriptionTrial } from './SubscriptionTrialCard'
import { leaveOnPurpose } from './leaveGuard'
import { buildCreateSubscriptionMessage } from './request'
import { useCreatePreview } from './useCreatePreview'

import type { ReactNode } from 'react'

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`
const day = (date: Date) => format(date, 'MMM d, yyyy')

/** A labelled part of the review: its grey label, then what it holds. */
const Part = ({ label, children }: { label: ReactNode; children: ReactNode }) => (
  <section className="flex flex-col gap-3">
    <span className="text-xs text-muted-foreground">{label}</span>
    {children}
  </section>
)

/** What on the left, its value on the right, with a quieter note under it. */
const Kv = ({ rows }: { rows: [string, ReactNode, ReactNode?][] }) => (
  <dl className={CONTAINER}>
    {rows.map(([label, value, note]) => (
      <div
        key={label}
        className="flex justify-between gap-3 px-3.5 py-2.5 [&+&]:border-t-[0.5px] [&+&]:border-foreground/[0.08]"
      >
        <dt className="whitespace-nowrap text-muted-foreground">{label}</dt>
        <dd className="flex min-w-0 flex-col items-end text-right">
          <span>{value}</span>
          {note && <span className="text-xs text-muted-foreground">{note}</span>}
        </dd>
      </div>
    ))}
  </dl>
)

const Cell = ({
  right = false,
  muted = false,
  children,
}: {
  right?: boolean
  muted?: boolean
  children?: ReactNode
}) => (
  <td
    className={cn(
      'whitespace-nowrap border-t-[0.5px] border-foreground/[0.08] px-3.5 py-2',
      right && 'text-right tabular-nums',
      muted && 'text-muted-foreground'
    )}
  >
    {children}
  </td>
)

/**
 * Before creating: what happens when it is created, its first invoice as the server previews it,
 * then what was set, part by part.
 */
export const StepReviewAndCreate = () => {
  const navigate = useNavigate()
  const basePath = useBasePath()
  const { previousStep } = useWizard()
  const state = useAtomValue(createSubscriptionAtom)
  const figures = useAtomValue(phaseFiguresAtom)
  const queryClient = useQueryClient()

  const customerQuery = useQuery(
    getCustomerById,
    { id: state.customerId! },
    { enabled: !!state.customerId }
  )
  const planQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: state.planVersionId! },
    { enabled: !!state.planVersionId }
  )
  const sale = useSubscriptionSale(state)
  const previewQuery = useCreatePreview(state)
  const netTermsDefault = useDefaultNetTerms(state)
  const saleCharges = useSaleCharges(state)
  const plan = planQuery.data?.plan?.plan
  const alreadyHad =
    state.startOfferMode === 'plan' ? previewQuery.data?.startOfferAlreadyHad : undefined
  const trial = useSubscriptionTrial({
    planId: plan?.id,
    planName: plan?.name,
    planTrial: planQuery.data?.plan?.trial?.terms,
    planLoaded: planQuery.isSuccess,
    isFreePlan: plan?.planType === PlanType.FREE,
    withheld: !!alreadyHad,
  })

  const createSubscriptionMutation = useMutation(createSubscription, {
    onSuccess: async () => {
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listSubscriptions.parent,
          cardinality: undefined,
        }),
      })
    },
  })

  const refusal = trialRefusal(createSubscriptionMutation.error) ?? trialRefusal(previewQuery.error)
  const offerIssue = startOfferIssue(state)
  const currency = sale.currency

  if (!currency) {
    return <Skeleton height={200} />
  }

  const handleCreate = async () => {
    try {
      const created = await createSubscriptionMutation.mutateAsync({
        subscription: {
          ...buildCreateSubscriptionMessage(state, currency, sale.handle),
          entitlements: draftsToSpecs(state.entitlements),
        },
        portal: state.portal,
      })
      toast.success('Subscription created successfully')
      if (created.subscription?.warnings.includes('plan_sold_for_mismatch'))
        toast.warning('Created for another target than the plan is sold for.')
      // Created: on to the subscription, without the leave guard asking.
      leaveOnPurpose()
      navigate(`${basePath}/subscriptions/${created.subscription?.id}`)
    } catch (error) {
      toast.error(rpcErrorMessage(error, 'The subscription could not be created'))
    }
  }

  const customer = customerQuery.data?.customer
  const customerName = customer?.name ?? 'The customer'
  const invoice = previewQuery.data?.invoice
  const overlaps = previewQuery.data?.unfilteredOverlaps ?? []
  const trialDays = trial.hasTrial ? trial.days : 0
  const onDate = state.activationCondition === ActivationCondition.ON_START
  const billingStart = onDate ? addDays(state.startDate, trialDays) : undefined
  const firstOn = billingStart ? day(billingStart) : 'when billing starts'
  const netTerms = state.netTerms ?? netTermsDefault?.netTerms ?? 0
  const today = differenceInCalendarDays(state.startDate, new Date()) === 0
  const offline =
    state.paymentMethodsType === 'bankTransfer' || state.paymentMethodsType === 'external'
  const onlineMethods =
    state.cardEnabled && state.directDebitEnabled
      ? 'card, direct debit'
      : state.cardEnabled
        ? 'card'
        : 'direct debit'

  // A plan that bills nothing writes no invoice; later phases may bill.
  const noInvoice = !!saleCharges?.billsNothing && (figures?.length ?? 0) <= 1
  // Every price at zero and no phase to come: there is no payment to collect.
  const nothingToCollect =
    (plan?.planType === PlanType.FREE || !!saleCharges?.chargesNothing) &&
    (figures?.length ?? 0) <= 1

  const happens: [string, ReactNode, ReactNode?][] = [
    [
      'Starts',
      state.activationCondition === ActivationCondition.MANUAL
        ? 'On activation'
        : state.activationCondition === ActivationCondition.ON_CHECKOUT
          ? 'At checkout'
          : today
            ? 'Today'
            : day(state.startDate),
      state.activationCondition === ActivationCondition.ON_CHECKOUT
        ? `Checkout link for ${customerName}`
        : undefined,
    ],
    ...(alreadyHad
      ? [['Start offer', alreadyHad, 'Already had, not given'] as [string, ReactNode, ReactNode]]
      : []),
    ...(noInvoice
      ? [['First invoice', 'No invoice · nothing to bill'] as [string, ReactNode]]
      : invoice
        ? [
            [
              'First invoice',
              formatCurrency(invoice.total, currency),
              [
                billingStart ? `Issued ${firstOn}` : 'Issued when billing starts',
                netTerms === 0
                  ? 'due on receipt'
                  : billingStart
                    ? `due ${day(addDays(billingStart, netTerms))}`
                    : `net ${netTerms}`,
              ].join(' · '),
            ] as [string, ReactNode, ReactNode],
          ]
        : []),
    ...(state.skipPastInvoices ? [['Past periods', 'Not invoiced'] as [string, ReactNode]] : []),
  ]

  const regular = invoice?.lineItems.filter(l => l.kind !== LineItemKind.MINIMUM_SHORTFALL) ?? []
  const topUp = invoice?.lineItems.filter(l => l.kind === LineItemKind.MINIMUM_SHORTFALL) ?? []
  const topUpAmount = topUp.reduce((sum, l) => sum + Number(l.subtotal), 0)
  const regularAmount = regular.reduce((sum, l) => sum + Number(l.subtotal), 0)
  // The invoice's discount holds its coupon rows (a start offer's among them): counted once.
  const discount = Math.max(
    Number(invoice?.discount ?? 0),
    invoice?.couponLineItems.reduce((sum, c) => sum + Number(c.total), 0) ?? 0
  )
  const prorated = invoice?.lineItems.find(l => l.isProrated)

  const minimums = figures
    ? minimumsOf(
        figures,
        firstMinimum(state, planQuery.data?.plan?.version?.minimumCommitment, currency)
      )
    : []
  const months = figures?.reduce((sum, f) => sum + (f.months ?? 0), 0) ?? 0
  const last = figures?.at(-1)
  const ends = state.endDate
    ? [day(state.endDate), undefined]
    : last && last.months !== undefined && billingStart
      ? [day(addMonths(billingStart, months)), `after ${plural(months, 'month')}`]
      : last && last.months !== undefined
        ? [`After ${plural(months, 'month')}`, undefined]
        : ['Until cancelled', undefined]

  return (
    <div className="flex flex-col gap-8">
      <Part label={<span className={SECTION_TITLE}>Review</span>}>
        <Kv rows={happens} />
        {(refusal ?? offerIssue) && (
          <p className="text-xs text-destructive">{refusal ?? offerIssue}</p>
        )}
        {overlaps.length > 0 && (
          <Alert variant="warning">
            <AlertDescription className="text-xs">
              Shares metrics with {overlaps.map(overlap => overlap.planName).join(', ')} ·{' '}
              {state.resourceId ? 'the older one bills them' : 'both bill the same events'}
            </AlertDescription>
          </Alert>
        )}
      </Part>

      <Part label={`First invoice${billingStart && !noInvoice ? ` · ${firstOn}` : ''}`}>
        {noInvoice ? (
          <p className={cn(CONTAINER, 'px-4 py-6 text-center text-muted-foreground')}>
            No invoice · nothing to bill
          </p>
        ) : previewQuery.isLoading ? (
          <div className={cn(CONTAINER, 'p-4')}>
            <Skeleton height={20} width={200} className="mb-2" />
            <Skeleton height={14} width={150} />
          </div>
        ) : !invoice ? (
          <p className={cn(CONTAINER, 'px-4 py-6 text-center text-muted-foreground')}>
            {/* The server's refusal, which creating would meet too (a start too far back). */}
            {previewQuery.error && !refusal
              ? rpcErrorMessage(previewQuery.error, 'The first invoice can’t be computed')
              : 'The first invoice can’t be computed'}
          </p>
        ) : (
          <div className={cn(CONTAINER, 'overflow-x-auto')}>
            <table className="w-full border-collapse">
              <thead>
                <tr className="text-left text-xs text-muted-foreground">
                  <th className="px-3.5 py-2 font-normal">Item</th>
                  <th className="px-3.5 py-2 text-right font-normal">Qty</th>
                  <th className="px-3.5 py-2 text-right font-normal">Unit price</th>
                  <th className="px-3.5 py-2 text-right font-normal">Amount</th>
                </tr>
              </thead>
              <tbody>
                {regular.map(line => (
                  <tr key={line.id}>
                    <Cell>{line.name}</Cell>
                    <Cell right>{line.quantity ? Number(line.quantity).toLocaleString() : 1}</Cell>
                    <Cell right muted>
                      {line.unitPrice ? formatMajor(line.unitPrice, currency) : ''}
                    </Cell>
                    <Cell right>{formatCurrency(line.subtotal, currency)}</Cell>
                  </tr>
                ))}
                {discount > 0 && (
                  <tr>
                    <Cell muted>Discounts</Cell>
                    <Cell />
                    <Cell />
                    <Cell right>{formatCurrency(-discount, currency)}</Cell>
                  </tr>
                )}
                <tr>
                  <Cell muted>Subtotal</Cell>
                  <Cell />
                  <Cell />
                  <Cell right>{formatCurrency(regularAmount - discount, currency)}</Cell>
                </tr>
                {topUpAmount > 0 && (
                  <tr>
                    <Cell>
                      Minimum commitment top-up{' '}
                      <span className="text-xs text-faint-foreground">
                        to {formatCurrency(regularAmount - discount + topUpAmount, currency)}
                      </span>
                    </Cell>
                    <Cell />
                    <Cell />
                    <Cell right>{formatCurrency(topUpAmount, currency)}</Cell>
                  </tr>
                )}
                {Number(invoice.taxAmount) > 0 && (
                  <tr>
                    <Cell muted>Tax</Cell>
                    <Cell />
                    <Cell />
                    <Cell right>{formatCurrency(invoice.taxAmount, currency)}</Cell>
                  </tr>
                )}
                <tr>
                  <Cell>
                    <b className="font-medium">Total</b>
                  </Cell>
                  <Cell />
                  <Cell />
                  <Cell right>
                    <b className="font-semibold">{formatCurrency(invoice.total, currency)}</b>
                  </Cell>
                </tr>
              </tbody>
            </table>
          </div>
        )}
        {prorated && (
          <span className="text-xs text-faint-foreground">
            Prorated: {prorated.startDate} – {prorated.endDate}
          </span>
        )}
      </Part>

      <Part label="Customer and plan">
        <Kv
          rows={[
            [
              'Customer',
              customer?.name ?? <Skeleton height={14} width={120} />,
              customer?.alias || customer?.billingEmail,
            ],
            [
              'Plan',
              <>
                {plan?.name ?? <Skeleton height={14} width={120} />}
                {sale.options.length > 1 && sale.option && (
                  <span className="text-muted-foreground"> · {sale.option.name}</span>
                )}
              </>,
              currency,
            ],
          ]}
        />
        {state.customerId && (
          // Renders only where the tenant has resource types; it carries its own label.
          <div className={cn(CONTAINER, 'px-4 py-3 empty:hidden')}>
            <SubscribedForSummary
              customerId={state.customerId}
              customerName={customer?.name ?? ''}
              resourceId={state.resourceId}
              soldForTypeId={plan?.soldForResourceTypeId}
              metricsNotAttributed={previewQuery.data?.metricsNotAttributed}
            />
          </div>
        )}
      </Part>

      <Part label="Start and end">
        <Kv
          rows={[
            [
              'Starts',
              state.activationCondition === ActivationCondition.MANUAL
                ? 'When you activate it'
                : state.activationCondition === ActivationCondition.ON_CHECKOUT
                  ? 'Once the customer completes checkout'
                  : today
                    ? `Today, ${day(state.startDate)}`
                    : day(state.startDate),
            ],
            [
              'Free trial',
              trialDays ? plural(trialDays, 'day') : 'None',
              trialDays
                ? trialReviewNote(billingStart ? firstOn : trial.billingStarts, trial.note)
                : undefined,
            ],
            ['Ends', ends[0], ends[1]],
            ...(state.term
              ? [
                  ['Term', state.term.term ? termWords(state.term.term) : 'No term'] as [
                    string,
                    ReactNode,
                  ],
                ]
              : []),
          ]}
        />
      </Part>

      {figures && figures.length > 0 && (
        <Part label={figures.length > 1 ? 'Phases' : 'Recurring'}>
          <Kv
            rows={figures.map((figure, i) => {
              const monthly = Number(figure.monthly ?? 0)
              const floor = Math.max(monthly, minimums[i] ?? 0)
              return [
                figures.length > 1 ? figure.label : 'Recurring',
                phaseInvoicedText(figure, minimums[i], n => formatMajor(n, currency)) ??
                  `${formatMajor(floor, currency)} / month`,
                [
                  figure.plan ? `on ${figure.plan}` : undefined,
                  floor > monthly + 0.004
                    ? `minimum · charges ${formatMajor(monthly, currency)}`
                    : undefined,
                  figure.usage ? '+ usage' : undefined,
                  figure.months ? plural(figure.months, 'month') : 'until the end',
                ]
                  .filter(Boolean)
                  .join(' · '),
              ]
            })}
          />
        </Part>
      )}

      <Part label="Billing configuration">
        <Kv
          rows={[
            [
              'Billing cycle',
              (figures?.length ?? 0) > 1
                ? 'On the start day'
                : billingDayLabel(state.billingDayAnchor),
              (figures?.length ?? 0) > 1
                ? 'fixed while there are phases'
                : prorated
                  ? 'first period prorated'
                  : undefined,
            ],
            nothingToCollect
              ? ['Payment', 'Nothing to collect', 'no charge on this subscription']
              : [
                  'Payment',
                  {
                    online: `Online (${onlineMethods})`,
                    bankTransfer: 'Bank transfer',
                    external: 'External',
                  }[state.paymentMethodsType],
                  `${netTerms ? `Net ${netTerms}` : 'Due on receipt'} · ${
                    state.chargeAutomatically && !offline
                      ? 'collected automatically'
                      : 'not collected automatically'
                  }`,
                ],
            [
              'Invoices',
              state.autoAdvanceInvoices ? 'Finalized automatically' : 'Reviewed before finalizing',
              [
                state.purchaseOrder ? `PO ${state.purchaseOrder}` : 'No PO',
                state.invoiceMemo ? 'a memo' : undefined,
              ]
                .filter(Boolean)
                .join(' · '),
            ],
          ]}
        />
      </Part>

      {env.entitlementsEnabled && state.entitlements.length > 0 && (
        <Part label="Features">
          <Kv
            rows={productGroups(state.entitlements, e => e.feature.product).flatMap(group =>
              group.items.map(
                e =>
                  [e.feature.name, grantValueText(e.spec, e.feature, 'subscription')] as [
                    string,
                    ReactNode,
                  ]
              )
            )}
          />
        </Part>
      )}

      <StepActions>
        {/* Refused: why, by the button, until another try (a toast is gone before it is read). */}
        {createSubscriptionMutation.error && !refusal && (
          <p role="alert" className="mr-auto text-xs text-destructive">
            {rpcErrorMessage(
              createSubscriptionMutation.error,
              'The subscription could not be created'
            )}
          </p>
        )}
        <Button type="button" variant="secondary" size="sm" onClick={previousStep}>
          Back
        </Button>
        <Button
          type="button"
          onClick={handleCreate}
          disabled={createSubscriptionMutation.isPending || !!offerIssue}
          variant="primary"
          size="sm"
        >
          {createSubscriptionMutation.isPending ? 'Creating…' : 'Create subscription'}
        </Button>
      </StepActions>
    </div>
  )
}
