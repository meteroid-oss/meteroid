import {
  Button,
  Command,
  CommandEmpty,
  CommandInput,
  CommandItem,
  CommandList,
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@md/ui'
import { ChevronDownIcon } from 'lucide-react'
import { useState } from 'react'

import { feeTypeToHuman } from '@/features/plans/pricecomponents/utils'
import { protoFeeTypeToComponentFeeType } from '@/features/pricing/formData'
import { ProductIcon } from '@/features/productCatalog/items/ProductIcon'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useQuery } from '@/lib/connectrpc'
import { listProductsWithPrices } from '@/rpc/api/products/v1/products-ProductsService_connectquery'

import type { ProductWithPrice } from '@/rpc/api/products/v1/models_pb'

/** The catalog's products in a dropdown, searched as typed: the one picked is reused. */
export const CatalogProductPicker = ({
  currency,
  familyLocalId,
  onPick,
}: {
  currency: string
  familyLocalId?: string
  onPick: (item: ProductWithPrice) => void
}) => {
  const [open, setOpen] = useState(false)
  const [search, setSearch] = useState('')
  const query = useDebounceValue(search.trim(), 250)
  const { data, isPending } = useQuery(
    listProductsWithPrices,
    {
      currency,
      query: query || undefined,
      familyLocalId,
      pagination: { perPage: 20, page: 0 },
    },
    { enabled: open }
  )
  const products = (data?.products ?? []).filter(item => item.product)

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button variant="outline" size="sm" className="h-9 shrink-0 gap-1.5" role="combobox">
          From the catalog <ChevronDownIcon size={14} className="text-muted-foreground" />
        </Button>
      </PopoverTrigger>
      <PopoverContent className="w-80 p-0" align="end">
        <Command shouldFilter={false}>
          <CommandInput
            placeholder="Search products…"
            className="h-9"
            value={search}
            onValueChange={setSearch}
          />
          <CommandList>
            <CommandEmpty>{isPending ? 'Loading…' : 'No product found.'}</CommandEmpty>
            {products.map(item => {
              const product = item.product!
              return (
                <CommandItem
                  key={product.id}
                  value={product.id}
                  onSelect={() => {
                    setOpen(false)
                    onPick(item)
                  }}
                  className="gap-2"
                >
                  <ProductIcon icon={product.icon} color={product.color} size="sm" />
                  <span className="min-w-0 flex-1 truncate">{product.name}</span>
                  {product.feeType !== undefined && (
                    <span className="shrink-0 text-xs text-muted-foreground">
                      {feeTypeToHuman(protoFeeTypeToComponentFeeType(product.feeType))}
                    </span>
                  )}
                </CommandItem>
              )
            })}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  )
}
