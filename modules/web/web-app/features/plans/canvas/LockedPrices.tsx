import { skipToken } from '@connectrpc/connect-query'
import {
  Badge,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  Skeleton,
} from '@md/ui'
import { Fragment, useState } from 'react'
import { useSearchParams } from 'react-router'

import { DetailSection } from '@/components/layouts/DetailLayout'
import { slotItems } from '@/edition'
import { grantDefinitionLabel, grantMonths, windowLabel } from '@/features/offers/grants'
import { CurrencyBar } from '@/features/plans/currencies/CurrencyBar'
import {
  optionCell,
  orderCurrencies,
  pricedCurrencies,
  unpricedIn,
} from '@/features/plans/currencies/priceCells'
import { useIsDraftVersion, usePlanWithVersion } from '@/features/plans/hooks/usePlan'
import { PriceComponentSection } from '@/features/plans/pricecomponents/PriceComponentSection'
import { usePlanStart } from '@/features/plans/trial/planStart'
import { useQuery } from '@/lib/connectrpc'
import { PlanType } from '@/rpc/api/plans/v1/models_pb'
import { listPriceComponents } from '@/rpc/api/pricecomponents/v1/pricecomponents-PriceComponentsService_connectquery'

import { PriceChip } from './ChargeRow'
import { OptionBar } from './PlanOptions'
import { chipParts, countsWords, rowWords } from './billingWords'
import { atPhasePrice, contextFrom, firstInvoiceLine } from './planLines'

import type { ContextOf, StartPrices } from './planLines'
import type { OptionLike } from '@/features/plans/currencies/priceCells'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'

/**
 * A published version's prices, one option and currency at a time; "View all" shows the grid.
 * With phases, those of the phase picked above (`?phase=<offset months>`, the first by default):
 * its prices in place of the list ones, struck, and what it offers for a while. The plan's trial
 * comes first, and its start offer's grants while they run. On a draft, the phase picked is
 * priced here: a price opens its form for the option and currency shown.
 */
export const LockedPrices = () => {
  const { plan, version } = usePlanWithVersion()
  const isDraft = useIsDraftVersion()
  const [params, setParams] = useSearchParams()
  const [viewingAll, setViewingAll] = useState(false)
  const list = useQuery(
    listPriceComponents,
    version ? { planVersionId: version.id } : skipToken
  ).data
  const startPrices = slotItems('planDetail.startPrices')[0]
  const start = startPrices?.useStartPrices({ planVersionId: version?.id })
  const offsetMonths = Number(params.get('phase')) || 0
  const phase = startPrices?.useStartPrices({ planVersionId: version?.id, offsetMonths })
  const { trial, trialLabels, grants, grantNames } = usePlanStart()
  const phaseEditor = startPrices?.usePhasePriceEditor?.({
    planVersionId: version?.id,
    offsetMonths,
  })
  const editor = isDraft && phaseEditor?.canEdit ? phaseEditor : undefined
  if (!version) return null
  // A draft prices its list here only with a phase picked: no such phase, its list editor.
  if (isDraft && !phase) return <PriceComponentSection />
  // A Free plan holds products without a price and has no currency (ADR-0028).
  const isFree = plan?.planType === PlanType.FREE
  const components = list?.components ?? []
  const options: OptionLike[] = version.options
  const currencies = orderCurrencies(
    [version.currency, ...pricedCurrencies(components)],
    version.currency
  )
  const contextOf = contextFrom(list)
  // Shared with the draft editor through the URL; a currency it is not sold in falls back.
  const picked = params.get('currency')
  const currency = picked && currencies.includes(picked) ? picked : currencies[0]
  const selected = options.find(option => option.alias === params.get('option')) ?? options[0]
  const setQuery = (key: 'currency' | 'option', value: string) =>
    setParams(
      prev => {
        const query = new URLSearchParams(prev)
        query.set(key, value)
        return query
      },
      { replace: true }
    )
  // The first invoice is the first phase's: told under it only.
  const invoice =
    offsetMonths === 0 &&
    selected &&
    firstInvoiceLine(components, selected.id, currency, contextOf, start)
  const phaseName = phase && [phase.label, phase.when].filter(Boolean).join(', ')
  const [trialDays, ...trialTerms] = trialLabels
  const showsTrial = offsetMonths === 0 && !!trial
  const startGrants = grants.filter(grant => {
    const { to } = grantMonths(grant.window, trial?.durationDays)
    return to === undefined || to > offsetMonths
  })
  const first =
    offsetMonths !== 0
      ? `What subscriptions bill in ${phase?.when ?? 'this phase'}`
      : trial
        ? `What every new subscription bills after its ${trial.durationDays}-day trial`
        : phase
          ? 'What every new subscription bills first'
          : undefined

  return (
    <DetailSection
      title={
        isFree ? (
          'Products'
        ) : phaseName ? (
          <>
            Products & pricing{' '}
            <span className="font-normal text-muted-foreground">· {phaseName}</span>
          </>
        ) : (
          'Products & pricing'
        )
      }
      description={
        isFree
          ? undefined
          : first
            ? `${first}.${editor ? " Click a price to set this phase's, in the option and currency shown; struck prices are the list." : phase ? ' Struck prices are the list.' : ''}`
            : 'What subscribers on this plan pay, per option and currency.'
      }
      actions={
        !isFree &&
        components.length > 0 &&
        options.length * currencies.length > 1 && (
          <Button variant="secondary" size="sm" onClick={() => setViewingAll(true)}>
            View all
          </Button>
        )
      }
    >
      {!list || !selected ? (
        <Skeleton className="h-24 w-full" />
      ) : components.length === 0 ? (
        <p className="text-sm text-muted-foreground">
          {isFree ? 'No products' : 'No charges: nothing is billed.'}
        </p>
      ) : (
        <>
          {(options.length > 1 || currencies.length > 1) && (
            <div className="flex flex-wrap items-center justify-between gap-3">
              {options.length > 1 ? (
                <OptionBar
                  options={options}
                  selected={selected}
                  isDraft={false}
                  readOnly
                  warns={option => unpricedIn(components, option.id, currency).length > 0}
                  onSelect={option => setQuery('option', option.alias)}
                />
              ) : (
                <span />
              )}
              {currencies.length > 1 && (
                <CurrencyBar
                  tabs={currencies}
                  currency={currency}
                  defaultCurrency={version.currency}
                  components={components}
                  options={options}
                  isDraft={false}
                  readOnly
                  onCurrency={next => setQuery('currency', next)}
                />
              )}
            </div>
          )}
          <ul className="divide-y divide-border/60 rounded-md border border-border">
            {showsTrial && (
              <OfferRow
                name={isFree ? 'Reverse trial' : 'Trial'}
                when={trialTerms.join(' · ')}
                gives={isFree ? trialDays : `${trialDays}, free`}
                tone="success"
              />
            )}
            {components.map(component => (
              <LockedCharge
                key={component.id}
                component={component}
                option={selected}
                currency={currency}
                contextOf={contextOf}
                phasePrice={phase?.prices[component.id]}
                onEdit={editor && (() => editor.edit(component.id, selected.id, currency))}
                onList={editor && (() => editor.toList(component.id, selected.id, currency))}
              />
            ))}
            {startGrants.map(grant => (
              <OfferRow
                key={grant.key}
                name="Start offer"
                when={windowLabel(grant.window)}
                gives={grantDefinitionLabel(grant, grantNames)}
              />
            ))}
            {phase?.offers?.map(offer => (
              <OfferRow key={offer.key} name="Offer" when={offer.when} gives={offer.label} />
            ))}
          </ul>
          {invoice && <p className="text-xs text-muted-foreground">{invoice}</p>}
        </>
      )}
      {editor?.dialog}
      {viewingAll && (
        <AllPricesDialog
          version={version.version}
          components={components}
          options={options}
          currencies={currencies}
          contextOf={contextOf}
          onClose={() => setViewingAll(false)}
        />
      )}
    </DetailSection>
  )
}

/** A row under the charges: what a subscription gets for a while, and when. */
const OfferRow = ({
  name,
  when,
  gives,
  tone = 'info',
}: {
  name: string
  when?: string
  gives?: string
  tone?: 'info' | 'success'
}) => (
  <li className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 px-3 py-2.5">
    <div className="flex min-w-0 flex-wrap items-baseline gap-x-2">
      <span className="text-sm font-semibold">{name}</span>
      {when && <span className="text-xs text-muted-foreground">{when}</span>}
    </div>
    {gives && <Badge variant={tone}>{gives}</Badge>}
  </li>
)

/**
 * A charge in the option and currency shown: what it is, and its price chip or "Not sold". Priced
 * otherwise by the phase shown: that price, the list one struck beside it.
 */
const LockedCharge = ({
  component,
  option,
  currency,
  contextOf,
  phasePrice,
  onEdit,
  onList,
}: {
  component: PriceComponent
  option: OptionLike
  currency: string
  contextOf: ContextOf
  phasePrice?: StartPrices['prices'][string]
  /** A draft's phase: opens its price form. */
  onEdit?: () => void
  /** A draft's phase: its list price again. */
  onList?: () => void
}) => {
  const ctx = contextOf(component)
  const included = component.prices.length === 0
  const cell = optionCell(component, option.id, currency)
  const words = rowWords(cell, currency, ctx)
  const phased =
    phasePrice && words ? cell.map(price => atPhasePrice(price, phasePrice, option.id)) : []
  const phaseWords = phased.length > 0 ? rowWords(phased, currency, ctx) : undefined
  const struck = words && phaseWords && phaseWords.amount !== words.amount
  const description = included
    ? 'Included without a price'
    : [countsWords(cell[0] ?? component.prices[0], ctx), words?.billed].filter(Boolean).join(' · ')

  return (
    <li className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 px-3 py-2.5">
      <div className="flex min-w-0 flex-wrap items-baseline gap-x-2">
        <span className="truncate text-sm font-semibold">{component.name}</span>
        <span className="text-xs text-muted-foreground">{description}</span>
      </div>
      {included ? (
        <span className="text-sm text-muted-foreground">Included</span>
      ) : struck ? (
        <span className="flex items-baseline gap-2">
          {onList && (
            <Button
              variant="ghost"
              size="sm"
              className="h-6 px-1.5 text-xs text-muted-foreground"
              onClick={onList}
            >
              Use list price
            </Button>
          )}
          <span className="text-xs tabular-nums text-muted-foreground line-through">
            {chipParts(words.amount).strong}
          </span>
          <PriceChip
            prices={phased}
            currency={currency}
            missing="Not sold"
            ctx={ctx}
            isDraft={!!onEdit}
            onEdit={onEdit ?? (() => undefined)}
            tone="phase"
          />
        </span>
      ) : (
        <PriceChip
          prices={cell}
          currency={currency}
          missing="Not sold"
          ctx={ctx}
          isDraft={!!onEdit && words !== undefined}
          onEdit={onEdit ?? (() => undefined)}
        />
      )}
    </li>
  )
}

/** Every price of the version: its charges × options, currency by currency. */
const AllPricesDialog = ({
  version,
  components,
  options,
  currencies,
  contextOf,
  onClose,
}: {
  version: number
  components: PriceComponent[]
  options: OptionLike[]
  currencies: string[]
  contextOf: ContextOf
  onClose: () => void
}) => (
  <Dialog open onOpenChange={open => !open && onClose()}>
    <DialogContent className="max-w-[min(64rem,calc(100vw-2rem))]">
      <DialogHeader>
        <DialogTitle>Prices · v{version}</DialogTitle>
        <DialogDescription>
          Every charge in each {options.length > 1 ? 'option and currency' : 'currency'}.
        </DialogDescription>
      </DialogHeader>
      <div className="max-h-[70vh] overflow-auto">
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-border text-left text-xs text-muted-foreground">
              <th scope="col" className="py-2 pr-4 font-medium">
                Charge
              </th>
              {options.map(option => (
                <th key={option.id} scope="col" className="py-2 pr-4 font-medium">
                  {options.length > 1 ? option.name : 'Price'}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {currencies.map(currency => (
              <Fragment key={currency}>
                {currencies.length > 1 && (
                  <tr>
                    <th
                      scope="rowgroup"
                      colSpan={options.length + 1}
                      className="pb-1 pt-3 text-left font-mono text-xs font-medium text-muted-foreground"
                    >
                      {currency}
                    </th>
                  </tr>
                )}
                {components.map(component => {
                  const ctx = contextOf(component)
                  return (
                    <tr key={component.id} className="border-b border-border/60 last:border-0">
                      <th scope="row" className="py-2 pr-4 text-left font-medium">
                        {component.name}
                      </th>
                      {options.map(option => {
                        const words =
                          component.prices.length === 0
                            ? 'Included'
                            : rowWords(optionCell(component, option.id, currency), currency, ctx)
                                ?.amount
                        return (
                          <td
                            key={option.id}
                            className={
                              words ? 'py-2 pr-4 tabular-nums' : 'py-2 pr-4 text-muted-foreground'
                            }
                          >
                            {words ?? 'Not sold'}
                          </td>
                        )
                      })}
                    </tr>
                  )
                })}
              </Fragment>
            ))}
          </tbody>
        </table>
      </div>
    </DialogContent>
  </Dialog>
)
