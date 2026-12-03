import { skipToken } from '@connectrpc/connect-query'
import { useState } from 'react'

import {
  type Preview,
  ProductEntitlements,
  useHeldProducts,
} from '@/features/entitlements/products/ProductEntitlements'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import { useQuery } from '@/lib/connectrpc'
import { getResolvedEntitlementsForSelection } from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'

import type { SelectionInput } from '@/features/entitlements/resolved/useResolvedEntitlements'

/**
 * What the plan and the chosen add-ons give, by product. The features this deal grants on top are
 * rows of its first phase.
 */
export const EntitlementsBlock = ({ selection }: { selection: SelectionInput }) => {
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
    <EditorSection id="quote-entitlements" title="Entitlements">
      <ProductEntitlements
        ownerName="the plan and add-ons"
        held={held}
        resolved={resolved.data?.entitlements}
        isResolving={resolved.isFetching}
        preview={preview}
        onPreviewChange={setPreview}
      />
    </EditorSection>
  )
}
