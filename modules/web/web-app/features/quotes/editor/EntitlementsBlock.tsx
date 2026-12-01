import { skipToken } from '@connectrpc/connect-query'
import { Badge } from '@md/ui'
import { useState } from 'react'

import { containedFramedTable } from '@/features/customers/cards/ContainedTableSection'
import {
  type Preview,
  ProductEntitlements,
  useHeldProducts,
} from '@/features/entitlements/products/ProductEntitlements'
import { SelectionGrantsEditor } from '@/features/entitlements/rows/DraftGrantsEditor'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import { useQuery } from '@/lib/connectrpc'
import { getResolvedEntitlementsForSelection } from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'

import type { SelectionInput } from '@/features/entitlements/resolved/useResolvedEntitlements'
import type { GrantDraft } from '@/features/entitlements/rows/grantDraft'

interface EntitlementsBlockProps {
  selection: SelectionInput
  pending: GrantDraft[]
  onChange: (pending: GrantDraft[]) => void
}

/** What the plan and the chosen add-ons give, by product, then the rows this deal adds. */
export const EntitlementsBlock = ({ selection, pending, onChange }: EntitlementsBlockProps) => {
  const [actions, setActions] = useState<HTMLDivElement | null>(null)
  const [preview, setPreview] = useState<Preview>()
  const held = useHeldProducts(
    selection.planVersionId,
    selection.addOnIds,
    selection.extraProductIds
  )
  const resolved = useQuery(
    getResolvedEntitlementsForSelection,
    selection.planVersionId
      ? {
          planVersionId: selection.planVersionId,
          addOnIds: selection.addOnIds,
          extraProductIds: selection.extraProductIds ?? [],
          attributes: preview ? { [preview.key]: preview.value } : {},
        }
      : skipToken
  )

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
      <ProductEntitlements
        ownerName="the plan and add-ons"
        held={held}
        resolved={resolved.data?.entitlements}
        isResolving={resolved.isFetching}
        preview={preview}
        onPreviewChange={setPreview}
      />
      <div className="flex flex-col gap-2">
        <h3 className="text-sm font-semibold">For this deal</h3>
        <div className={containedFramedTable}>
          <SelectionGrantsEditor
            selection={selection}
            drafts={pending}
            onChange={onChange}
            actionsTarget={actions}
          />
        </div>
      </div>
    </EditorSection>
  )
}
