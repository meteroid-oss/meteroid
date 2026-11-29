import { Badge } from '@md/ui'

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

/** What the quote's selection gives, with the grants added on top: a section of the form. */
export const EntitlementsBlock = ({ selection, pending, onChange }: EntitlementsBlockProps) => (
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
  >
    {/* Its table set as the app's other contained, compact tables. */}
    <div className={containedFramedTable}>
      <SelectionGrantsEditor selection={selection} drafts={pending} onChange={onChange} />
    </div>
  </EditorSection>
)
