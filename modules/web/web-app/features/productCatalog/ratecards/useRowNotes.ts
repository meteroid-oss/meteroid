import { slotItems } from '@/edition'

import { mergeRowNotes } from './rowNotes'

import type { RateCardRowsContext } from '@/edition/types'

/** The modules' notes on the rates table, and the dialogs their row actions open. */
export const useRowNotes = (ctx: RateCardRowsContext) => {
  // The module list is fixed at build time, so each render calls the same hooks in the same order.
  const results = slotItems('rateCardSheet.rows').map(source => source.useRows(ctx))
  return { ...mergeRowNotes(results), dialogs: results.map(result => result?.dialogs) }
}
