import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  capDenominations,
  creditRuleLabels,
  creditRuleLines,
  creditRuleSummary,
  defaultCreditRule,
  denominationsLabel,
  featureRuleLines,
  planRuleScope,
  usageDenominations,
} from '@/features/plans/creditRule'
import { CreditUnitSchema } from '@/rpc/api/creditunits/v1/models_pb'
import {
  CreditExhaustedRuleSchema,
  CreditExhaustedRule_Kind,
  CreditUnitRuleSchema,
} from '@/rpc/api/plans/v1/models_pb'
import { PriceComponentSchema } from '@/rpc/api/pricecomponents/v1/models_pb'
import { PriceSchema } from '@/rpc/api/prices/v1/models_pb'

import type { MessageInitShape } from '@bufbuild/protobuf'

type PriceInit = MessageInitShape<typeof PriceSchema>

const component = (price: PriceInit) =>
  create(PriceComponentSchema, { prices: [create(PriceSchema, price)] })

const usage = (creditUnitId?: string) =>
  component({
    pricing: { case: 'usagePricing', value: {} },
    creditUnit: creditUnitId ? { creditUnitId, rate: '0' } : undefined,
  } as PriceInit)

const pack = component({ pricing: { case: 'creditPricing', value: {} } } as PriceInit)
const fee = component({ pricing: { case: 'ratePricing', value: {} } } as PriceInit)
const units = [
  create(CreditUnitSchema, { id: 'cu', code: 'tok', pluralName: 'Tokens', precision: 2 }),
]

describe('creditRuleLabels', () => {
  it("read a credit limit's own pair, and the plan's cap", () => {
    expect(creditRuleLabels[CreditExhaustedRule_Kind.PAUSE]).toBe('Deny access')
    expect(creditRuleLabels[CreditExhaustedRule_Kind.INVOICE]).toBe('Allow overage')
    expect(creditRuleLabels[CreditExhaustedRule_Kind.INVOICE_UP_TO]).toBe(
      'Allow overage up to a cap, then deny access'
    )
  })
})

describe('defaultCreditRule', () => {
  it('denies access at zero for a plan that grants credit or prices usage in credits, else invoices', () => {
    expect(defaultCreditRule([fee, usage()])).toBe('INVOICE')
    expect(defaultCreditRule([fee, pack])).toBe('PAUSE')
    expect(defaultCreditRule([usage('cu')])).toBe('PAUSE')
  })
})

describe('usageDenominations', () => {
  it('lists the currency and credit units usage is charged in, else the currency', () => {
    expect(usageDenominations([usage(), usage('cu')], 'eur', units).map(d => d.code)).toEqual([
      'EUR',
      'TOK',
    ])
    expect(usageDenominations([usage('cu')], 'EUR', units).map(d => d.code)).toEqual(['TOK'])
    expect(usageDenominations([fee], 'EUR', units).map(d => d.code)).toEqual(['EUR'])
  })
})

describe('creditRuleSummary', () => {
  it('says the default, and caps in their own units', () => {
    expect(creditRuleSummary(undefined, [pack], [])).toBe('Deny access (default)')
    const denominations = usageDenominations([usage('cu')], 'EUR', units)
    const capped = create(CreditExhaustedRuleSchema, {
      kind: CreditExhaustedRule_Kind.INVOICE_UP_TO,
      caps: [{ denomination: 'TOK', amount: 150000n }],
    })
    expect(creditRuleSummary(capped, [], denominations)).toBe(
      'Allow overage up to 1500 Tokens, then deny access'
    )
  })
})

describe('the rule in effect per credit unit', () => {
  const allUnits = [
    ...units,
    create(CreditUnitSchema, {
      id: 'cu_e',
      code: 'EMAILS',
      pluralName: 'Email credits',
      precision: 0,
    }),
  ]
  const components = [usage(), usage('cu'), usage('cu_e')]
  const denominations = usageDenominations(components, 'EUR', allUnits)
  const capped = create(CreditExhaustedRuleSchema, {
    kind: CreditExhaustedRule_Kind.INVOICE_UP_TO,
    caps: [
      { denomination: 'EUR', amount: 50000n },
      { denomination: 'EMAILS', amount: 500n },
    ],
  })
  const unitRule = (id: string, code: string, rule: typeof capped, setBy?: [string, string]) =>
    create(CreditUnitRuleSchema, {
      creditUnitId: id,
      creditUnitCode: code,
      rule,
      setByFeatureId: setBy?.[0],
      setByFeatureName: setBy?.[1],
    })

  it("keeps the version's rule alone when no feature sets one", () => {
    const rules = [unitRule('cu', 'tok', capped), unitRule('cu_e', 'EMAILS', capped)]
    expect(creditRuleLines(capped, components, denominations, rules, allUnits)).toEqual([
      { summary: 'Allow overage up to 500 EUR / 500 Email credits, then deny access' },
    ])
  })

  it("names the feature that sets a unit, with only that unit's cap", () => {
    const rules = [
      unitRule('cu', 'tok', capped),
      unitRule('cu_e', 'EMAILS', capped, ['feat_e', 'Emails']),
    ]
    expect(creditRuleLines(capped, components, denominations, rules, allUnits)).toEqual([
      { subject: 'EUR, Tokens', summary: 'Allow overage up to 500 EUR, then deny access' },
      {
        subject: 'Email credits',
        summary: 'Allow overage up to 500 Email credits, then deny access',
        setBy: { featureId: 'feat_e', featureName: 'Emails' },
      },
    ])
  })

  it('names the unit when the feature setting it has no name', () => {
    const invoice = create(CreditExhaustedRuleSchema, { kind: CreditExhaustedRule_Kind.INVOICE })
    const rules = [unitRule('cu_e', 'EMAILS', invoice, ['feat_e', ''])]
    expect(
      featureRuleLines(usageDenominations([usage()], 'EUR', allUnits), rules, allUnits)
    ).toEqual([
      {
        subject: 'Email credits',
        summary: 'Allow overage',
        setBy: { featureId: 'feat_e', featureName: 'EMAILS' },
      },
    ])
  })

  it('names a unit set by a feature that usage is not priced in', () => {
    const pause = create(CreditExhaustedRuleSchema, { kind: CreditExhaustedRule_Kind.PAUSE })
    const rules = [unitRule('cu_e', 'EMAILS', pause, ['feat_e', 'Emails'])]
    expect(
      featureRuleLines(usageDenominations([usage()], 'EUR', allUnits), rules, allUnits)
    ).toEqual([
      {
        subject: 'Email credits',
        summary: 'Deny access',
        setBy: { featureId: 'feat_e', featureName: 'Emails' },
      },
    ])
  })

  describe("the plan's own control", () => {
    const pause = create(CreditExhaustedRuleSchema, { kind: CreditExhaustedRule_Kind.PAUSE })

    it('governs every denomination when no feature sets one', () => {
      const scope = planRuleScope(denominations, [unitRule('cu_e', 'EMAILS', capped)], allUnits)
      expect(scope.governed.map(d => d.code)).toEqual(['EUR', 'TOK', 'EMAILS'])
      expect(scope.byFeature).toEqual([])
    })

    it('governs the denominations no feature sets, the others read their feature', () => {
      const scope = planRuleScope(
        denominations,
        [unitRule('cu_e', 'EMAILS', pause, ['feat_e', 'Emails'])],
        allUnits
      )
      expect(denominationsLabel(scope.governed)).toBe('EUR, Tokens')
      expect(scope.byFeature).toEqual([
        {
          subject: 'Email credits',
          summary: 'Deny access',
          setBy: { featureId: 'feat_e', featureName: 'Emails' },
        },
      ])
    })

    it('governs nothing when a feature sets every denomination usage is priced in', () => {
      const emailsOnly = usageDenominations([usage('cu_e')], 'EUR', allUnits)
      const scope = planRuleScope(
        emailsOnly,
        [unitRule('cu_e', 'EMAILS', pause, ['feat_e', 'Emails'])],
        allUnits
      )
      expect(scope.governed).toEqual([])
      expect(scope.byFeature.map(l => l.subject)).toEqual(['Email credits'])
    })

    it('matches unit codes whatever their case', () => {
      const scope = planRuleScope(
        denominations,
        [unitRule('cu', 'Tok', pause, ['feat_t', 'Tokens'])],
        allUnits
      )
      expect(scope.governed.map(d => d.code)).toEqual(['EUR', 'EMAILS'])
    })
  })

  it('takes no cap for a unit whose feature denies access at zero', () => {
    const pause = create(CreditExhaustedRuleSchema, { kind: CreditExhaustedRule_Kind.PAUSE })
    const invoice = create(CreditExhaustedRuleSchema, { kind: CreditExhaustedRule_Kind.INVOICE })
    expect(
      capDenominations(denominations, [
        unitRule('cu_e', 'EMAILS', pause, ['feat_e', 'Emails']),
      ]).map(d => d.code)
    ).toEqual(['EUR', 'TOK'])
    expect(
      capDenominations(denominations, [
        unitRule('cu_e', 'EMAILS', invoice, ['feat_e', 'Emails']),
      ]).map(d => d.code)
    ).toEqual(['EUR', 'TOK', 'EMAILS'])
  })
})
