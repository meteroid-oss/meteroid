import {
  MultiSelect,
  MultiSelectContent,
  MultiSelectEmpty,
  MultiSelectItem,
  MultiSelectList,
  MultiSelectSearch,
  MultiSelectTrigger,
  MultiSelectValue,
} from '@md/ui'
import { useEffect, useMemo, useState } from 'react'
import { z } from 'zod'

import { useDebounceValue } from '@/hooks/useDebounce'
import { useQuery } from '@/lib/connectrpc'
import { searchProducts } from '@/rpc/api/products/v1/products-ProductsService_connectquery'

export const productScopeSchema = z.object({
  mode: z.enum(['all', 'selected']),
  productIds: z.array(z.string()),
})

export type ProductScopeValues = z.infer<typeof productScopeSchema>

export const defaultProductScope: ProductScopeValues = { mode: 'all', productIds: [] }

/** Call from the form's `superRefine` wherever the field is shown. */
export const refineProductScope = (
  scope: ProductScopeValues,
  ctx: z.RefinementCtx,
  path: (string | number)[] = ['productScope']
) => {
  if (scope.mode === 'selected' && scope.productIds.length === 0) {
    ctx.addIssue({
      code: 'custom',
      path: [...path, 'productIds'],
      message: 'Choose at least one product',
    })
  }
}

/** The `applicableProductIds` of a grant request: empty applies to every product. */
export const applicableProductIds = (scope: ProductScopeValues): string[] =>
  scope.mode === 'selected' ? scope.productIds : []

export const ProductMultiSelect = ({
  value,
  onChange,
  allowedProductIds,
}: {
  value: string[]
  onChange: (ids: string[]) => void
  allowedProductIds?: ReadonlySet<string>
}) => {
  const [search, setSearch] = useState<string | undefined>(undefined)
  const query = useDebounceValue(search?.trim() || undefined, 250)
  const list = useQuery(searchProducts, {
    query,
    pagination: { perPage: 20, page: 0 },
  })
  const results = useMemo(
    () =>
      (list.data?.products ?? []).filter(
        product => !allowedProductIds || allowedProductIds.has(product.id)
      ),
    [list.data?.products, allowedProductIds]
  )

  // Names of products seen in any search, so a selection stays legible once the search moves on.
  const [names, setNames] = useState<Record<string, string>>({})
  useEffect(() => {
    if (results.length === 0) return
    setNames(previous => {
      const next = { ...previous }
      for (const product of results) next[product.id] = product.name
      return next
    })
  }, [results])

  const optionIds = useMemo(() => {
    const resultIds = results.map(product => product.id)
    const seen = new Set(resultIds)
    return [...resultIds, ...value.filter(id => !seen.has(id))]
  }, [results, value])

  return (
    <MultiSelect value={value} onValueChange={onChange} onSearch={setSearch}>
      <MultiSelectTrigger>
        <MultiSelectValue placeholder="Choose products" maxDisplay={3} maxItemLength={24} />
      </MultiSelectTrigger>
      <MultiSelectContent>
        <MultiSelectSearch placeholder="Search products…" />
        <MultiSelectList>
          <MultiSelectEmpty>No products found</MultiSelectEmpty>
          {optionIds.map(id => (
            <MultiSelectItem key={id} value={id} label={names[id] ?? id}>
              {names[id] ?? id}
            </MultiSelectItem>
          ))}
        </MultiSelectList>
      </MultiSelectContent>
    </MultiSelect>
  )
}
