import { minorUnitsToInputAtPrecision } from '@/features/credit/amounts'
import { CREDIT_ALLOWED_STATUS, CREDIT_DENIED_STATUS } from '@/features/entitlements/model'
import { currencyPrecision } from '@/lib/data/currency-precision'
import { CreditExhaustedRule_Kind } from '@/rpc/api/plans/v1/models_pb'

import type { CreditUnit } from '@/rpc/api/creditunits/v1/models_pb'
import type { CreditExhaustedRule, CreditUnitRule } from '@/rpc/api/plans/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { Price } from '@/rpc/api/prices/v1/models_pb'

export type CreditRuleKey = 'INVOICE' | 'PAUSE' | 'INVOICE_UP_TO'

// The words of a credit limit's own choice ("Deny access" / "Allow overage"), plus the plan's cap.
export const creditRuleLabels: Record<CreditExhaustedRule_Kind, string> = {
  [CreditExhaustedRule_Kind.INVOICE]: CREDIT_ALLOWED_STATUS,
  [CreditExhaustedRule_Kind.PAUSE]: CREDIT_DENIED_STATUS,
  [CreditExhaustedRule_Kind.INVOICE_UP_TO]: 'Allow overage up to a cap, then deny access',
}

/** A currency or credit unit the plan charges usage in, which a cap is expressed in. */
export type Denomination = { code: string; precision: number; label: string }

const prices = (components: PriceComponent[]): Price[] =>
  components.flatMap(component => component.prices)

const chargesUsage = (price: Price) =>
  price.pricing.case === 'usagePricing' || price.pricing.case === 'capacityPricing'

/** The rule only governs usage: a version that charges none has nothing to stop or invoice. */
export const versionChargesUsage = (components: PriceComponent[]): boolean =>
  prices(components).some(chargesUsage)

/**
 * Deny access at zero when the version grants credit (a pack, included or paid) or prices usage in
 * a credit unit, as the server does when it publishes a version whose rule was not chosen.
 */
export const defaultCreditRule = (components: PriceComponent[]): CreditRuleKey =>
  prices(components).some(price => price.creditUnit || price.pricing.case === 'creditPricing')
    ? 'PAUSE'
    : 'INVOICE'

export const creditRuleKey = (kind: CreditExhaustedRule_Kind): CreditRuleKey =>
  CreditExhaustedRule_Kind[kind] as CreditRuleKey

/** The denominations the version charges usage in, the plan currency when it charges none. */
export const usageDenominations = (
  components: PriceComponent[],
  currency: string,
  units: CreditUnit[] | undefined
): Denomination[] => {
  const found = new Map<string, Denomination>()
  for (const price of prices(components).filter(chargesUsage)) {
    const unit = price.creditUnit
      ? units?.find(candidate => candidate.id === price.creditUnit?.creditUnitId)
      : undefined
    if (price.creditUnit && !unit) continue
    const denomination = unit
      ? { code: unit.code.toUpperCase(), precision: unit.precision, label: unit.pluralName }
      : { code: currency.toUpperCase(), precision: currencyPrecision(currency), label: currency }
    found.set(denomination.code, denomination)
  }
  if (found.size === 0) {
    found.set(currency.toUpperCase(), {
      code: currency.toUpperCase(),
      precision: currencyPrecision(currency),
      label: currency,
    })
  }
  return [...found.values()]
}

/** "Allow overage up to 500 EUR, then deny access"; the default is said as such. */
export const creditRuleSummary = (
  rule: CreditExhaustedRule | undefined,
  components: PriceComponent[],
  denominations: Denomination[]
): string => {
  if (!rule)
    return `${creditRuleLabels[CreditExhaustedRule_Kind[defaultCreditRule(components)]]} (default)`
  if (rule.kind !== CreditExhaustedRule_Kind.INVOICE_UP_TO) return creditRuleLabels[rule.kind]
  const caps = rule.caps.map(cap => {
    const denomination = denominations.find(candidate => candidate.code === cap.denomination)
    const amount = minorUnitsToInputAtPrecision(cap.amount, denomination?.precision ?? 0)
    return `${amount} ${denomination?.label ?? cap.denomination}`
  })
  return caps.length > 0
    ? `Allow overage up to ${caps.join(' / ')}, then deny access`
    : creditRuleLabels[rule.kind]
}

const normalized = (code: string) => code.trim().toUpperCase()

const capsIn = (rule: CreditExhaustedRule, denominations: Denomination[]): CreditExhaustedRule => ({
  ...rule,
  caps: rule.caps.filter(cap =>
    denominations.some(d => normalized(d.code) === normalized(cap.denomination))
  ),
})

/** One line of "When credit runs out": what applies to `subject`, and the feature deciding it. */
export type CreditRuleLine = {
  /** The currencies and credit units it covers; unset when it is the version's rule for all of them. */
  subject?: string
  summary: string
  setBy?: { featureId: string; featureName: string }
}

/** The units whose rule a feature counted from them sets, in place of the version's. */
export const featureSetRules = (unitRules: CreditUnitRule[]) =>
  unitRules.filter(
    (r): r is CreditUnitRule & { setByFeatureId: string } => !!r.setByFeatureId && !!r.rule
  )

/** "Email credits: Deny access", set by the feature counted from them. */
export const featureRuleLines = (
  denominations: Denomination[],
  unitRules: CreditUnitRule[],
  units: CreditUnit[] | undefined
): CreditRuleLine[] =>
  featureSetRules(unitRules).map(r => {
    const unit = units?.find(u => u.id === r.creditUnitId)
    const denomination = denominations.find(
      d => normalized(d.code) === normalized(r.creditUnitCode)
    ) ?? {
      code: normalized(r.creditUnitCode),
      precision: unit?.precision ?? 0,
      label: unit?.pluralName ?? r.creditUnitCode,
    }
    const rule = r.rule as CreditExhaustedRule
    return {
      subject: denomination.label,
      summary: creditRuleSummary(capsIn(rule, [denomination]), [], [denomination]),
      setBy: { featureId: r.setByFeatureId, featureName: r.setByFeatureName || r.creditUnitCode },
    }
  })

/** What the version's own rule decides, beside the units whose rule a feature sets. */
export type PlanRuleScope = {
  /** The denominations the version's rule decides: all of them when no feature sets one. */
  governed: Denomination[]
  byFeature: CreditRuleLine[]
}

export const planRuleScope = (
  denominations: Denomination[],
  unitRules: CreditUnitRule[],
  units: CreditUnit[] | undefined
): PlanRuleScope => {
  const set = new Set(featureSetRules(unitRules).map(r => normalized(r.creditUnitCode)))
  return {
    governed: denominations.filter(d => !set.has(normalized(d.code))),
    byFeature: featureRuleLines(denominations, unitRules, units),
  }
}

/** "EUR, Tokens": the denominations a rule line covers. */
export const denominationsLabel = (denominations: Denomination[]) =>
  denominations.map(d => d.label).join(', ')

/** The version's rule, then each unit a feature sets the rule of; the version's alone without such a unit. */
export const creditRuleLines = (
  rule: CreditExhaustedRule | undefined,
  components: PriceComponent[],
  denominations: Denomination[],
  unitRules: CreditUnitRule[],
  units: CreditUnit[] | undefined
): CreditRuleLine[] => {
  const { governed, byFeature } = planRuleScope(denominations, unitRules, units)
  if (byFeature.length === 0)
    return [{ summary: creditRuleSummary(rule, components, denominations) }]
  const own = governed.length
    ? [
        {
          subject: denominationsLabel(governed),
          summary: creditRuleSummary(rule && capsIn(rule, governed), components, governed),
        },
      ]
    : []
  return [...own, ...byFeature]
}

/** The denominations a cap applies to: a unit whose feature denies access at zero never invoices past it. */
export const capDenominations = (denominations: Denomination[], unitRules: CreditUnitRule[]) => {
  const denied = new Set(
    featureSetRules(unitRules)
      .filter(r => r.rule?.kind === CreditExhaustedRule_Kind.PAUSE)
      .map(r => normalized(r.creditUnitCode))
  )
  return denominations.filter(d => !denied.has(normalized(d.code)))
}
