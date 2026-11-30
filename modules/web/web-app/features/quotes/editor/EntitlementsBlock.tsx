import { Badge } from '@md/ui'
import { useState } from 'react'

import { containedFramedTable } from '@/features/customers/cards/ContainedTableSection'
import { SelectionGrantsEditor } from '@/features/entitlements/rows/DraftGrantsEditor'
import { EditorSection } from '@/features/quotes/editor/EditorSection'

import type { SelectionInput } from '@/features/entitlements/resolved/useResolvedEntitlements'
import type { GrantDraft } from '@/features/entitlements/rows/grantDraft'

interface EntitlementsBlockProps {
  selection: SelectionInput
  pending: GrantDraft[]
  onChange: (pending: GrantDraft[]) => void
}

/**
 * What the quote's selection gives, with the grants added on top: a section of the form, its
 * Pin all and Add beside the title (as on a new subscription), the grants in a contained table.
 */
export const EntitlementsBlock = ({ selection, pending, onChange }: EntitlementsBlockProps) => {
  const [actions, setActions] = useState<HTMLDivElement | null>(null)
  return (
    <EditorSection
      id="quote-entitlements"
      title={
        <span className="flex items-center gap-2">
          Entitlements
          {pending.length > 0 && (
            <Badge variant="secondary" size="sm">
              {pending.length} added
            </Badge>
          )}
        </span>
      }
      description="The feature access the subscription grants: the plan's and its add-ons', and what this quote adds."
      aside={<div ref={setActions} className="contents" />}
    >
      <div className={containedFramedTable}>
        <SelectionGrantsEditor
          selection={selection}
          drafts={pending}
          onChange={onChange}
          actionsTarget={actions}
          emptyText="The plan grants no features. Add an entitlement to give this customer access on top of it."
        />
      </div>
    </EditorSection>
  )
}
