import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { taxNote } from '@/features/invoices/taxNote'
import {
  DetailedInvoiceSchema,
  TaxBreakdownItemSchema,
  TaxExemptionType,
} from '@/rpc/api/invoices/v1/models_pb'

const invoice = (
  taxInclusive: boolean,
  ...items: { name?: string; exemptionType?: TaxExemptionType; exemptionReason?: string }[]
) =>
  create(DetailedInvoiceSchema, {
    taxInclusive,
    taxBreakdown: items.map(item => create(TaxBreakdownItemSchema, item)),
  })

describe('taxNote', () => {
  it('says whether the prices include the tax charged, whatever the tax is called', () => {
    expect(taxNote(invoice(true, { name: 'VAT exempt-free 20%' }))).toEqual(['Prices include tax.'])
    expect(taxNote(invoice(false, { name: 'Reverse VAT' }))).toEqual([
      'Tax is added to the prices above.',
    ])
  })

  it('states an exemption by its own mention, else by its kind', () => {
    const reverse = invoice(false, {
      exemptionType: TaxExemptionType.REVERSE_CHARGE,
      exemptionReason: 'Autoliquidation',
    })
    expect(taxNote(reverse)).toEqual(['Autoliquidation'])
    expect(taxNote(invoice(false, { exemptionType: TaxExemptionType.REVERSE_CHARGE }))).toEqual([
      'Tax to be accounted for by the recipient (reverse charge).',
    ])
    expect(
      taxNote(invoice(true, { exemptionType: TaxExemptionType.EXPORT }, { name: 'VAT 20%' }))
    ).toEqual(['Not subject to tax (export).', 'Prices include tax.'])
  })

  it('claims no exemption the engine did not establish', () => {
    expect(taxNote(invoice(false, { exemptionType: TaxExemptionType.NOT_REGISTERED }))).toEqual([
      'No tax applied.',
    ])
    expect(taxNote(invoice(false))).toEqual(['No tax applied.'])
  })
})
