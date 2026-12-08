import { type DetailedInvoice, TaxExemptionType } from '@/rpc/api/invoices/v1/models_pb'

const EXEMPTION: Partial<Record<TaxExemptionType, string>> = {
  [TaxExemptionType.REVERSE_CHARGE]: 'Tax to be accounted for by the recipient (reverse charge).',
  [TaxExemptionType.TAX_EXEMPT]: 'Tax exempt.',
  [TaxExemptionType.EXPORT]: 'Not subject to tax (export).',
  [TaxExemptionType.NO_VAT_TERRITORY]: 'Not subject to VAT in this territory.',
}

/**
 * What the invoice says about its tax, from its tax lines: each exemption's own mention, and
 * whether the prices include the tax charged. An untaxed line with no exemption established
 * claims none.
 */
export const taxNote = (invoice: Pick<DetailedInvoice, 'taxBreakdown' | 'taxInclusive'>) => {
  const notes = new Set<string>()
  let taxed = false
  for (const item of invoice.taxBreakdown) {
    const exemption = item.exemptionType
    if (exemption === undefined || exemption === TaxExemptionType.UNSPECIFIED) {
      taxed = true
      continue
    }
    const note = item.exemptionReason?.trim() || EXEMPTION[exemption]
    if (note) notes.add(note)
  }
  if (taxed) {
    notes.add(invoice.taxInclusive ? 'Prices include tax.' : 'Tax is added to the prices above.')
  }
  return notes.size > 0 ? [...notes] : ['No tax applied.']
}
