import { optionCell, pricedCurrencies, soldOptions } from '@/features/plans/currencies/priceCells'

import type { PlanOption } from '@/rpc/api/plans/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'

type Option = Pick<PlanOption, 'id' | 'name' | 'alias' | 'position'>

/** How a request names an option: its alias (the server takes the id as well). */
export const optionHandle = (option: Pick<Option, 'id' | 'alias'>) => option.alias || option.id

export const byPosition = <O extends Option>(options: O[]): O[] =>
  [...options].sort((a, b) => a.position - b.position)

export const findOption = <O extends Option>(options: O[], handle: string | undefined) =>
  handle ? options.find(o => o.alias === handle || o.id === handle) : undefined

/** The first option sold in `currency`, else the first one: the server's default. */
export const defaultOption = <O extends Option>(
  options: O[],
  components: PriceComponent[],
  currency: string
): O | undefined => {
  const ordered = byPosition(options)
  return soldOptions(ordered, components, currency)[0] ?? ordered[0]
}

/** The option `handle` names when the version has it, else the default one in `currency`. */
export const chosenOption = <O extends Option>(
  options: O[],
  components: PriceComponent[],
  currency: string,
  handle: string | undefined
): O | undefined => findOption(options, handle) ?? defaultOption(options, components, currency)

/** The customer's currency, which the plan (or the option asked) has no price in. */
export interface UnsoldIn {
  currency: string
  /** The option asked, when it is the one not sold there and the plan has several. */
  option?: string
}

/** A plan that bills nothing (ADR-0028), as a new subscription to it is sold. */
export interface FreeSale {
  /** The tenant's currency, a customer without one is provisionally sold in. */
  tenantCurrency: string
  /** The subscription adds a charge of its own (an add-on, an extra or overridden charge). */
  addsCharge: boolean
}

/**
 * The option and currency a new subscription is sold in, as the server resolves them: the option
 * asked, else the first sold. A customer with a currency buys in it, so `unsold` is set when the
 * plan has no price there. A customer without one buys in the plan's currency, else the first
 * the option is sold in. A plan that bills nothing (`free`) is sold in the customer's currency,
 * else provisionally in the tenant's, else in the plan's when the subscription adds a charge.
 */
export function newSubscriptionSale<O extends Option>(
  options: O[],
  components: PriceComponent[],
  {
    customerCurrency,
    planCurrency,
    handle,
    free,
  }: {
    customerCurrency?: string
    planCurrency: string
    handle?: string
    free?: FreeSale
  }
): { option?: O; currency: string; unsold?: UnsoldIn; provisional?: boolean } {
  const ordered = byPosition(options)
  const named = findOption(ordered, handle)
  const held = customerCurrency?.trim().toUpperCase() || undefined
  if (free) {
    const option = named ?? ordered[0]
    if (held) return { option, currency: held }
    if (free.addsCharge) return { option, currency: planCurrency }
    return { option, currency: free.tenantCurrency, provisional: true }
  }
  // A plan priced in no currency of its own (legacy or extra charges only) keeps the plan's.
  if (!ordered.length || components.every(c => c.prices.length === 0)) {
    const unsold =
      held && held !== planCurrency.trim().toUpperCase() ? { currency: held } : undefined
    return { option: named ?? ordered[0], currency: planCurrency, unsold }
  }
  const candidates = held
    ? [held]
    : [
        ...new Set(
          [planCurrency, ...pricedCurrencies(components)]
            .filter(c => Boolean(c?.trim()))
            .map(c => c.trim().toUpperCase())
        ),
      ]
  if (named) {
    const currency = candidates.find(c => soldOptions([named], components, c).length > 0)
    if (currency) return { option: named, currency }
    // A plan's only option is its default one, never shown: the plan is named instead.
    const option = ordered.length > 1 ? named.name : undefined
    const unsold = held ? { currency: held, option } : undefined
    return { option: named, currency: planCurrency, unsold }
  }
  for (const currency of candidates) {
    const [first] = soldOptions(ordered, components, currency)
    if (first) return { option: first, currency }
  }
  return {
    option: ordered[0],
    currency: planCurrency,
    unsold: held ? { currency: held } : undefined,
  }
}

/**
 * The charges as bought in `option`: each one's prices are that option's cell in `currency`, so
 * the price, the capacity levels and the cadence shown are the ones billed. A charge linked to no
 * option (made before options) keeps its prices.
 */
export const inOption = (
  components: PriceComponent[],
  option: Pick<Option, 'id'> | undefined,
  currency: string
): PriceComponent[] =>
  option
    ? components.map(c =>
        c.optionPrices.length ? { ...c, prices: optionCell(c, option.id, currency) } : c
      )
    : components
