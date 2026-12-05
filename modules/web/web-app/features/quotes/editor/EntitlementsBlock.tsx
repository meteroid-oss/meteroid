import { skipToken } from '@connectrpc/connect-query'
import { type ReactNode, useState } from 'react'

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
 * What the plan and the chosen add-ons give, by product, folded; above them the features the deal
 * grants on top, its "Add entitlement" beside the search. A quote's section, or (`EntitlementsPanel`)
 * the same under a title of the caller's.
 */
export const EntitlementsPanel = ({
  selection,
  children,
}: {
  selection: SelectionInput
  /**
   * What the deal grants on top: its rows, and its "Add entitlement" put in the element given
   * (beside the search).
   */
  children?: (addTarget: HTMLElement | null) => ReactNode
}) => {
  const [addTarget, setAddTarget] = useState<HTMLElement | null>(null)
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
    <>
      <p className="-mt-1 text-[13px] text-muted-foreground">
        Inherited from the plan and its add-ons. Grant extra access for this subscription only.
      </p>
      <ProductEntitlements
        ownerName="the plan and add-ons"
        held={held}
        resolved={resolved.data?.entitlements}
        isResolving={resolved.isFetching}
        preview={preview}
        onPreviewChange={setPreview}
        searchAction={children && <span ref={setAddTarget} className="contents" />}
        lead={children?.(addTarget)}
        foldLabel={children ? 'Included with the plan' : undefined}
      />
    </>
  )
}

export const EntitlementsBlock = (props: Parameters<typeof EntitlementsPanel>[0]) => (
  <EditorSection id="quote-entitlements" title="Entitlements">
    <EntitlementsPanel {...props} />
  </EditorSection>
)
