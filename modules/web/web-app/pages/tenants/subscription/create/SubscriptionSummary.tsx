import { Skeleton, cn } from '@md/ui'
import { useAtomValue } from 'jotai'

import { formDataToPrice } from '@/features/pricing'
import { CONTAINER } from '@/features/pricing/lines/editorStyles'
import { phaseInvoicedText } from '@/features/subscriptions/phaseInvoiced'
import { useQuery } from '@/lib/connectrpc'
import { PlanType } from '@/rpc/api/plans/v1/models_pb'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'
import { formatCurrency, formatMajor, toMajor } from '@/utils/numbers'

import { useSubscriptionTrial } from './SubscriptionTrialCard'
import { createSubscriptionAtom, phaseFiguresAtom } from './state'
import { useCreatePreview } from './useCreatePreview'

import type { CreateSubscriptionState } from './state'
import type { PhaseFigure } from '@/edition/types'
import type { MinimumCommitment } from '@/rpc/api/plans/v1/models_pb'
import type { ReactNode } from 'react'

/** The minimum in force in each phase (major units): the first's is the subscription's own. */
export const minimumsOf = (figures: PhaseFigure[], first: number): number[] => {
  const out: number[] = []
  figures.forEach((figure, i) => {
    const m = figure.minimum
    out.push(
      i === 0
        ? first
        : m.mode === 'amount'
          ? Number(m.amount)
          : m.mode === 'ended'
            ? 0
            : (out[i - 1] ?? 0)
    )
  })
  return out
}

/** The subscription's own minimum a period, in major units: the plan's unless set or dropped. */
export const firstMinimum = (
  state: Pick<CreateSubscriptionState, 'minimumOverride' | 'dropMinimum'>,
  planDefault: MinimumCommitment | undefined,
  currency: string
) => {
  const commitment = state.minimumOverride ?? (state.dropMinimum ? undefined : planDefault)
  return commitment ? Number(toMajor(BigInt(commitment.amountSubunit.toString()), currency)) : 0
}

/** Twelve months of the phases, each month at least its minimum, and the one-time fees. */
const yearOne = (figures: PhaseFigure[], minimums: number[], oneTime: number) => {
  let total = oneTime
  let phase = 0
  let phaseStart = 0
  for (let month = 0; month < 12; month++) {
    while (
      phase < figures.length - 1 &&
      figures[phase].months !== undefined &&
      month >= phaseStart + figures[phase].months!
    ) {
      phaseStart += figures[phase].months!
      phase++
    }
    total += Math.max(Number(figures[phase]?.monthly ?? 0), minimums[phase] ?? 0)
  }
  return total
}

const Kv = ({ label, value, note }: { label: string; value: ReactNode; note?: ReactNode }) => (
  <div className="flex justify-between gap-3 px-3.5 py-2.5 [&+&]:border-t-[0.5px] [&+&]:border-foreground/[0.08]">
    <span className="whitespace-nowrap text-muted-foreground">{label}</span>
    <span className="flex flex-col items-end text-right tabular-nums">
      {value}
      {note && <span className="text-xs text-muted-foreground">{note}</span>}
    </span>
  </div>
)

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`

/**
 * Beside the deal: what it is worth in its first year, its first invoice (the server's preview)
 * and what each phase bills a month, at least its minimum.
 */
export const SubscriptionSummary = () => {
  const state = useAtomValue(createSubscriptionAtom)
  const figures = useAtomValue(phaseFiguresAtom)
  const preview = useCreatePreview(state)
  const planQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: state.planVersionId! },
    { enabled: !!state.planVersionId }
  )
  const plan = planQuery.data?.plan?.plan
  const trial = useSubscriptionTrial({
    planId: plan?.id,
    planName: plan?.name,
    planTrial: planQuery.data?.plan?.trial?.terms,
    planLoaded: planQuery.isSuccess,
    isFreePlan: plan?.planType === PlanType.FREE,
    withheld: state.startOfferMode === 'plan' && !!preview.data?.startOfferAlreadyHad,
  })
  const currency = preview.currency

  if (!state.customerId || !state.planVersionId || !currency)
    return (
      <>
        <span className="text-muted-foreground">Summary</span>
        <p className={cn(CONTAINER, 'px-4 py-6 text-center text-muted-foreground')}>
          {state.customerId
            ? 'Choose the plan: what it bills, its first invoice and its value appear here.'
            : 'Choose the customer and the plan: what it bills, its first invoice and its value appear here.'}
        </p>
      </>
    )

  const invoice = preview.data?.invoice
  const minimums = figures
    ? minimumsOf(
        figures,
        firstMinimum(state, planQuery.data?.plan?.version?.minimumCommitment, currency)
      )
    : []
  const oneTime = state.components.extra.reduce((sum, extra) => {
    try {
      const price = formDataToPrice(extra.feeType, extra.formData, currency)
      return price.pricing.case === 'oneTimePricing'
        ? sum + Number(price.pricing.value.unitPrice || 0)
        : sum
    } catch {
      return sum
    }
  }, 0)
  const trialDays = trial.hasTrial ? trial.days : 0
  const firstNote = [
    trialDays
      ? `After the ${plural(trialDays, 'day')} trial`
      : state.activationCondition === ActivationCondition.ON_START
        ? undefined
        : state.activationCondition === ActivationCondition.ON_CHECKOUT
          ? 'At checkout'
          : 'When activated',
    invoice?.lineItems.some(line => line.isProrated) ? 'prorated' : undefined,
  ]
    .filter(Boolean)
    .join(' · ')

  return (
    <>
      {figures && (
        <div className="flex flex-col gap-0.5">
          <span className="text-muted-foreground">Contract value, year one</span>
          <span className="text-[28px] font-medium leading-[34px] tabular-nums">
            {formatMajor(yearOne(figures, minimums, oneTime), currency)}
          </span>
          <span className="text-xs text-faint-foreground">Before tax and usage</span>
        </div>
      )}
      <div className={CONTAINER}>
        <Kv
          label="First invoice"
          value={
            invoice ? (
              formatCurrency(invoice.total, currency)
            ) : preview.isError ? (
              <span className="text-muted-foreground">Unavailable</span>
            ) : (
              <Skeleton height={14} width={80} />
            )
          }
          note={firstNote || (invoice ? undefined : undefined)}
        />
        {figures?.map((figure, i) => {
          const monthly = Number(figure.monthly ?? 0)
          const floor = Math.max(monthly, minimums[i] ?? 0)
          return (
            <Kv
              key={i}
              label={figures.length > 1 ? figure.label : 'Recurring'}
              value={
                phaseInvoicedText(figure, minimums[i], n => formatMajor(n, currency)) ??
                `${formatMajor(floor, currency)} / month`
              }
              note={
                [
                  figure.plan ? `on ${figure.plan}` : undefined,
                  floor > monthly + 0.004
                    ? `minimum · charges ${formatMajor(monthly, currency)}`
                    : undefined,
                  figure.usage ? '+ usage' : undefined,
                ]
                  .filter(Boolean)
                  .join(' · ') || undefined
              }
            />
          )
        })}
      </div>
    </>
  )
}
