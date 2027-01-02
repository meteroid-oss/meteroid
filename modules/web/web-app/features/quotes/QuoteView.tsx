import { Card, CardContent } from '@md/ui'
import { FC, ReactNode } from 'react'

import { Slot } from '@/edition'
import { MinimumCommitmentDisplay, productScopeOptions } from '@/features/billing/minimumCommitment'
import { AddressLinesCompact } from '@/features/customers/cards/address/AddressCard'
import { GrantChips } from '@/features/offers/GrantChips'
import { QuoteContractValueSection, QuotePriceSchedule } from '@/features/quotes/QuotePriceSchedule'
import { QuoteDiscounts } from '@/features/quotes/QuoteViewDiscounts'
import {
  QuoteSignatureBlocks,
  QuoteSignerSlot,
  signerSlotsFromQuote,
} from '@/features/quotes/QuoteViewSigners'
import { QuoteTotalsRows } from '@/features/quotes/QuoteViewTotals'
import { QuoteLine, QuoteLinesTable, addOnLine } from '@/features/quotes/detail/QuoteLinesTable'
import { QuoteSections } from '@/features/quotes/detail/QuoteMarkdown'
import { startLabel } from '@/features/quotes/editor/quoteLabels'
import { documentOfferChips } from '@/features/quotes/quoteTerms'
import { quoteTrialLabel } from '@/features/quotes/quoteTrial'
import { env } from '@/lib/env'
import { customerDay } from '@/lib/utils/customerDay'
import { formatCurrency } from '@/lib/utils/numbers'
import { Customer } from '@/rpc/api/customers/v1/models_pb'
import { InvoicingEntity, InvoicingEntityPublic } from '@/rpc/api/invoicingentities/v1/models_pb'
import { MinimumCommitment } from '@/rpc/api/plans/v1/models_pb'
import {
  Quote,
  QuoteAddOn,
  QuoteComponent,
  QuoteCouponOffer,
  QuoteCouponTerms,
  QuotePriceStep,
  QuoteContractTerm,
  QuoteMilestone,
  QuoteSectionPlacement,
  QuoteSignature,
  QuoteTotals,
  QuoteTrialEndAction,
  QuoteVolumeAgreement,
} from '@/rpc/api/quotes/v1/models_pb'
import { formatDateOnly, parseAndFormatDate } from '@/utils/date'

export interface QuoteViewProps {
  quote: {
    quote?: Quote
    invoicingEntity?: InvoicingEntity | InvoicingEntityPublic
    customer?: Customer
    components?: QuoteComponent[]
    addOns?: QuoteAddOn[]
    couponTerms?: QuoteCouponTerms[]
    priceSchedule?: QuotePriceStep[]
    signatures?: QuoteSignature[]
    contractTerm?: QuoteContractTerm
    milestones?: QuoteMilestone[]
    volumeAgreement?: QuoteVolumeAgreement
  }
  mode?: 'preview' | 'detailed' | 'portal'
  className?: string
  subscriptionComponents?: QuoteLine[]
  /** Effective minimum-commitment term to show on the document (override or plan default). */
  minimumCommitment?: MinimumCommitment
  totals?: QuoteTotals
  /** The offer the quote gives, as its document reads it. */
  offer?: QuoteCouponOffer
  /** Comment count per line, keyed by the line's name (a comment's anchor). */
  commentCountByLine?: Record<string, number>
  /** Makes each line name a button, e.g. to discuss that line. */
  onLineSelect?: (lineName: string) => void
  selectedLine?: string
  /** Replaces the signers derived from the quote's recipients, countersigners and signatures. */
  signers?: QuoteSignerSlot[]
  /** The current signer's unsigned block becomes the call to sign. */
  onSign?: () => void
  signDisabled?: boolean
}

const LegalIdentifiers = ({
  vatNumber,
  legalNumber,
}: {
  vatNumber?: string
  legalNumber?: string
}) => (
  <>
    {vatNumber && <p>VAT number: {vatNumber}</p>}
    {legalNumber && <p>Registration number: {legalNumber}</p>}
  </>
)

const Section = ({ title, children }: { title: string; children: ReactNode }) => (
  <section className="mb-8">
    <h3 className="mb-3 font-semibold text-muted-foreground">{title}</h3>
    {children}
  </section>
)

const DetailRow = ({ label, value }: { label: string; value: ReactNode }) => (
  <div className="flex justify-between gap-4 text-sm">
    <span className="text-muted-foreground">{label}</span>
    <span className="text-right text-foreground">{value}</span>
  </div>
)

export const QuoteView: FC<QuoteViewProps> = ({
  quote,
  mode = 'detailed',
  className = '',
  subscriptionComponents,
  minimumCommitment,
  totals,
  offer,
  commentCountByLine,
  onLineSelect,
  selectedLine,
  signers,
  onSign,
  signDisabled,
}) => {
  const q = quote.quote
  const entity = quote.invoicingEntity

  const renderQuoteHeader = () => (
    <div className="mb-8 flex flex-col-reverse items-start justify-between gap-4 sm:flex-row">
      <div className="min-w-0">
        <h1 className="text-2xl font-bold text-foreground">Quote</h1>
        <p className="text-lg font-medium text-foreground">{q?.quoteNumber || 'DRAFT'}</p>
        <p className="mt-1 text-sm text-muted-foreground">
          {q?.createdAt ? parseAndFormatDate(q.createdAt) : new Date().toLocaleDateString()}
        </p>
        {q?.expiresAt && (
          <p className="mt-1 text-sm text-muted-foreground">
            Expires:{' '}
            <span className="text-foreground">{formatDateOnly(customerDay(q.expiresAt))}</span>
          </p>
        )}
        {q?.purchaseOrder && (
          <p className="mt-1 text-sm text-muted-foreground">
            Purchase order: <span className="text-foreground">{q.purchaseOrder}</span>
          </p>
        )}
      </div>
      {entity?.logoAttachmentId && (
        <div className="h-12 w-32 shrink-0 overflow-hidden rounded-lg">
          <img
            src={env.meteroidRestApiUri + '/files/v1/logo/' + entity.logoAttachmentId}
            alt={entity.legalName ? `${entity.legalName} logo` : 'Company logo'}
            className="h-full w-full object-contain object-left sm:object-right"
          />
        </div>
      )}
    </div>
  )

  const renderFromToSection = () => (
    <div className="mb-8 grid grid-cols-1 gap-6 sm:grid-cols-2 sm:gap-8">
      <div>
        <h3 className="mb-2 font-semibold text-muted-foreground">From</h3>
        <div className="text-sm text-muted-foreground">
          {entity ? (
            <>
              <p className="font-medium text-foreground">{entity.legalName}</p>
              {entity.city && (
                <AddressLinesCompact
                  address={{
                    city: entity.city,
                    country: entity.country,
                    line1: entity.addressLine1,
                    line2: entity.addressLine2,
                    state: entity.state,
                    zipCode: entity.zipCode,
                  }}
                />
              )}
              <LegalIdentifiers vatNumber={entity.vatNumber} legalNumber={entity.legalNumber} />
            </>
          ) : (
            <p className="font-medium text-foreground">Your Company</p>
          )}
        </div>
      </div>
      <div>
        <h3 className="mb-2 font-semibold text-muted-foreground">To</h3>
        <div className="break-words text-sm text-muted-foreground">
          {quote.customer ? (
            <>
              <p className="font-medium text-foreground">{quote.customer.name}</p>
              <p>{quote.customer.billingEmail}</p>
              {quote.customer.billingAddress && (
                <AddressLinesCompact address={quote.customer.billingAddress} />
              )}
              <LegalIdentifiers
                vatNumber={quote.customer.vatNumber}
                legalNumber={quote.customer.legalNumber}
              />
            </>
          ) : q?.customerId ? (
            <p className="font-medium text-foreground">Customer ID: {q.customerId}</p>
          ) : (
            <p className="font-medium text-muted-foreground">No customer selected</p>
          )}
        </div>
      </div>
    </div>
  )

  const lineProps = { commentCountByLine, onLineSelect, selectedLine }

  const renderPricing = () => {
    if (!q?.currency) {
      return (
        <div className="mb-8">
          <p className="font-medium text-muted-foreground">No currency selected</p>
        </div>
      )
    }
    const lines: QuoteLine[] =
      mode === 'preview' && subscriptionComponents ? subscriptionComponents : quote.components || []
    const addOns = quote.addOns ?? []

    return (
      <>
        <QuoteLinesTable
          lines={lines}
          currency={q.currency}
          displayOptions={q.displayOptions}
          {...lineProps}
        />
        {addOns.length > 0 && (
          <QuoteLinesTable
            lines={addOns.map(addOnLine)}
            currency={q.currency}
            label="Add-ons"
            displayOptions={q.displayOptions}
            hideWhenEmpty
            {...lineProps}
          />
        )}
        <QuoteDiscounts coupons={quote.couponTerms ?? []} />
        {totals && (
          <QuoteTotalsRows
            totals={totals}
            showListPrice={Boolean(q.displayOptions?.showListPrice)}
          />
        )}
        <QuotePriceSchedule
          steps={quote.priceSchedule ?? []}
          contract={totals?.contract}
          currency={q.currency}
        />
        {offer && (
          <div className="mb-8 px-3 sm:px-4">
            <GrantChips chips={documentOfferChips(offer)} />
          </div>
        )}
        <QuoteContractValueSection value={totals?.contract} currency={q.currency} />
      </>
    )
  }

  const renderSubscriptionDetails = () => {
    if (!q) return null
    // One date starts the subscription and its billing.
    const start = q.startDate || q.billingStartDate

    return (
      <Section title="Subscription">
        <div className="grid gap-x-8 gap-y-2 rounded-lg bg-muted/50 p-4 dark:bg-white/[0.052] lg:grid-cols-2">
          <DetailRow
            label="Starts"
            value={startLabel(start ? parseAndFormatDate(start) : undefined)}
          />
          {q.endDate && <DetailRow label="Ends" value={parseAndFormatDate(q.endDate)} />}
          {q.trialDuration !== undefined && q.trialDuration > 0 && (
            <DetailRow
              label="Trial"
              value={quoteTrialLabel({
                days: q.trialDuration,
                free: q.trialFree !== false,
                manual: q.trialEndAction === QuoteTrialEndAction.MANUAL,
              })}
            />
          )}
          {!!q.trialDuration && q.trialPlanName && (
            <DetailRow label="Features of" value={q.trialPlanName} />
          )}
          {q.billingDayAnchor && (
            <DetailRow label="Billing day" value={`Day ${q.billingDayAnchor} of each month`} />
          )}
          <DetailRow
            label="Payment terms"
            value={q.netTerms === 0 ? 'Due on receipt' : `Net ${q.netTerms} days`}
          />
        </div>
      </Section>
    )
  }

  const renderContractTerms = () => {
    const term = quote.contractTerm
    const agreement = quote.volumeAgreement
    if ((!minimumCommitment || !q?.currency) && !term && !agreement) return null

    // Scope is keyed by product; resolve product names from the quote's components.
    const componentOptions = productScopeOptions(quote.components || [])

    return (
      <Section title="Contract terms">
        <div className="flex flex-col gap-3 rounded-lg bg-muted/50 p-4 dark:bg-white/[0.052]">
          {term && <ContractTermRows term={term} currency={q?.currency ?? ''} />}
          {agreement && (
            <DetailRow
              label="Volume pricing"
              value={[agreement.name, agreement.metricNames.join(', ')].join(' · ')}
            />
          )}
          {minimumCommitment && q?.currency && (
            <MinimumCommitmentDisplay
              commitment={minimumCommitment}
              currency={q.currency}
              components={componentOptions}
            />
          )}
        </div>
      </Section>
    )
  }

  const renderPaymentSchedule = () => {
    const milestones = quote.milestones ?? []
    if (milestones.length === 0 || !q?.currency) return null
    const currency = q.currency
    return (
      <Section title="Payment Schedule">
        <div className="flex flex-col gap-2 rounded-lg bg-muted/50 p-4 dark:bg-white/[0.052] text-sm">
          {milestones.map((milestone, i) => (
            <div key={i} className="flex justify-between gap-4">
              <span>
                {milestone.label}
                <span className="text-muted-foreground"> · {milestoneDue(milestone)}</span>
              </span>
              <span className="tabular-nums">
                {formatCurrency(milestone.amountSubunit, currency)}
              </span>
            </div>
          ))}
        </div>
      </Section>
    )
  }

  const renderSignatures = () => (
    <section className="border-t border-foreground/10 pt-8">
      <h3 className="mb-4 font-semibold text-muted-foreground">Signatures</h3>
      <QuoteSignatureBlocks
        signers={signers ?? signerSlotsFromQuote(q, quote.signatures ?? [])}
        onSign={onSign}
        signDisabled={signDisabled}
      />
    </section>
  )

  return (
    <Card className={className}>
      <CardContent className="p-5 sm:p-8">
        {renderQuoteHeader()}
        {renderFromToSection()}
        {q?.overview && (
          <section className="mb-8">
            <h3 className="mb-2 font-semibold text-muted-foreground">Overview</h3>
            <p className="whitespace-pre-line text-sm text-muted-foreground">{q.overview}</p>
          </section>
        )}
        <QuoteSections sections={q?.sections} placement={QuoteSectionPlacement.BEFORE_PRICING} />
        {renderPricing()}
        <QuoteSections sections={q?.sections} placement={QuoteSectionPlacement.AFTER_PRICING} />
        {renderSubscriptionDetails()}
        {renderContractTerms()}
        {renderPaymentSchedule()}
        {q?.termsAndServices && (
          <section className="mb-8">
            <h3 className="mb-2 font-semibold text-muted-foreground">Terms and services</h3>
            <p className="whitespace-pre-line text-sm text-muted-foreground">
              {q.termsAndServices}
            </p>
          </section>
        )}
        <Slot name="quoteView.attachments" attachments={q?.attachments ?? []} mode={mode} />
        {renderSignatures()}
      </CardContent>
    </Card>
  )
}

const months = (n: number) =>
  n % 12 === 0 ? `${n / 12} year${n === 12 ? '' : 's'}` : `${n} months`

const milestoneDue = (milestone: QuoteMilestone) =>
  milestone.due === 'DATE' && milestone.dueDate
    ? parseAndFormatDate(milestone.dueDate)
    : milestone.due === 'EVENT'
      ? 'On an event, dated later'
      : 'On signature'

const cancellationText = (term: QuoteContractTerm, currency: string) => {
  if (term.cancellation === 'AT_TERM_END') return 'Locked until the term ends'
  if (term.cancellation !== 'WITH_FEE') return undefined
  if (term.terminationFeeSubunit !== undefined)
    return `Early termination fee: ${formatCurrency(term.terminationFeeSubunit, currency)}`
  return `Early termination fee: ${term.terminationFeePercent}% of the remaining fees`
}

/** The term the quote signs, as its subscription will renew (ADR-0022 §2). */
const ContractTermRows = ({ term, currency }: { term: QuoteContractTerm; currency: string }) => (
  <div className="grid gap-x-8 gap-y-2 lg:grid-cols-2">
    <DetailRow label="Term" value={`${months(term.termMonths)} from the start`} />
    <DetailRow
      label="Renewal"
      value={
        term.autoRenew
          ? `Renews automatically for ${months(term.renewalMonths)}${
              term.upliftPercent ? `, prices +${term.upliftPercent}% at each renewal` : ''
            }`
          : 'Ends with the term'
      }
    />
    {term.autoRenew && term.noticeDays > 0 && (
      <DetailRow
        label="Notice"
        value={`Cancel at least ${term.noticeDays} days before a term ends`}
      />
    )}
    {cancellationText(term, currency) && (
      <DetailRow label="Cancellation:" value={cancellationText(term, currency)} />
    )}
  </div>
)
