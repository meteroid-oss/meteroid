import type { CreditChange, CreditPeriodKey } from '@/features/entitlements/creditGrants'

export type RowWrite = 'create' | 'update' | 'none'

/** The credits are written first, then the row: a refused credit write leaves nothing written. */
export type RowSavePlan = { credits: CreditChange[]; row: RowWrite }

/**
 * A new amount writes the owner's `on` row with the credits when it has none (`creditsWriteRow`),
 * so the row is written only when its own fields changed, as an update of that row.
 */
export const planRowSave = ({
  hasRow,
  rowDirty,
  credits,
  creditsWriteRow,
}: {
  hasRow: boolean
  rowDirty: boolean
  credits: CreditChange[]
  creditsWriteRow: boolean
}): RowSavePlan => {
  if (credits.length === 0) return { credits, row: hasRow ? 'update' : 'create' }
  const rowWritten =
    hasRow || (creditsWriteRow && credits.some(change => change.amount !== undefined))
  if (!rowWritten) return { credits, row: 'create' }
  return { credits, row: rowDirty ? 'update' : 'none' }
}

export type RowSaveSteps = {
  writeCredits: (change: CreditChange) => Promise<void>
  writeRow: (write: Exclude<RowWrite, 'none'>) => Promise<void>
}

export type RowSaveResult =
  | { ok: true }
  | { ok: false; step: 'credits'; period: CreditPeriodKey; error: unknown }
  | { ok: false; step: 'row'; error: unknown }

/** Runs the plan in order and stops at the first refusal: the drawer stays open on it. */
export async function runRowSave(plan: RowSavePlan, steps: RowSaveSteps): Promise<RowSaveResult> {
  for (const change of plan.credits) {
    try {
      await steps.writeCredits(change)
    } catch (error) {
      return { ok: false, step: 'credits', period: change.period, error }
    }
  }
  if (plan.row !== 'none') {
    try {
      await steps.writeRow(plan.row)
    } catch (error) {
      return { ok: false, step: 'row', error }
    }
  }
  return { ok: true }
}

/**
 * Whether the saved grant's credits are unusable: every row of the feature on the owner is off.
 * The server says so of its own write; a row written after it decides from its value.
 */
export const savedFeatureOff = ({
  creditsFeatureOff,
  rowWritten,
  rowOff,
}: {
  creditsFeatureOff: boolean | undefined
  rowWritten: boolean
  rowOff: boolean
}) => (rowWritten ? rowOff : !!creditsFeatureOff)
