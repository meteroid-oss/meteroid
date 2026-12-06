import {
  Badge,
  Command,
  CommandGroup,
  CommandItem,
  CommandList,
  CommandSeparator,
  Popover,
  PopoverAnchor,
  PopoverContent,
} from '@md/ui'
import { Command as CommandPrimitive } from 'cmdk'
import { Loader2Icon, PlusIcon } from 'lucide-react'
import { useRef, useState } from 'react'

import { feeTypeToHuman } from '@/features/plans/pricecomponents/utils'
import { protoFeeTypeToComponentFeeType } from '@/features/pricing/formData'
import { ProductIcon } from '@/features/productCatalog/items/ProductIcon'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useQuery } from '@/lib/connectrpc'
import { listProductsWithPrices } from '@/rpc/api/products/v1/products-ProductsService_connectquery'

import { FIELD_BOX, FIELD_INPUT } from './fieldParts'

import type { ProductWithPrice } from '@/rpc/api/products/v1/models_pb'

/**
 * A charge's name, as one field: focused, it lists the catalog's products, the best matches of
 * what is typed first; one picked is reused. What is typed and not picked names a new product,
 * offered first as "New product “…”" (a creatable combobox).
 */
export const ProductNameCombobox = ({
  currency,
  familyLocalId,
  name,
  onNameChange,
  picked,
  onPick,
  placeholder = 'Name, or a product of the catalog',
  createLabel = 'New product',
  autoFocus,
  id,
}: {
  currency: string
  /** Products of this line only; all lines when unset. */
  familyLocalId?: string
  /** What is typed: the new charge's name. */
  name: string
  onNameChange: (name: string) => void
  /** The catalog's product reused, if one is. */
  picked?: ProductWithPrice
  onPick: (product: ProductWithPrice | undefined) => void
  placeholder?: string
  /** The create row's words, before the name typed: "New product “…”". */
  createLabel?: string
  autoFocus?: boolean
  id?: string
}) => {
  const [open, setOpen] = useState(false)
  const [active, setActive] = useState('')
  const boxRef = useRef<HTMLDivElement>(null)
  const pickedProduct = picked?.product
  const text = pickedProduct?.name ?? name
  const query = useDebounceValue(pickedProduct ? '' : name.trim(), 200)
  const { data, isFetching } = useQuery(
    listProductsWithPrices,
    {
      currency,
      query: query || undefined,
      familyLocalId,
      pagination: { perPage: 6, page: 0 },
    },
    { enabled: open }
  )
  const products = (data?.products ?? []).filter(item => item.product)
  const typed = name.trim()
  // Searching: typed and not yet asked (the debounce), or the answer on its way.
  const searching = open && !pickedProduct && (typed !== query || isFetching)
  const exact = products.some(item => item.product!.name.toLowerCase() === typed.toLowerCase())

  const type = (value: string) => {
    // Typing over a product picked starts a new name.
    if (pickedProduct) onPick(undefined)
    onNameChange(value)
    setOpen(true)
  }
  const pick = (item: ProductWithPrice) => {
    onPick(item)
    setOpen(false)
  }
  // A product picked stays closed on focus or click: typing or ↓ opens it again.
  const openUnlessPicked = () => {
    if (!pickedProduct) setOpen(true)
  }
  // The focus `autoFocus` gives as the dialog opens leaves the list closed over the form.
  const autoFocused = useRef(!!autoFocus)
  const focus = () => {
    if (autoFocused.current) {
      autoFocused.current = false
      return
    }
    openUnlessPicked()
  }

  return (
    <Command
      shouldFilter={false}
      value={active}
      onValueChange={setActive}
      className="overflow-visible bg-transparent"
    >
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverAnchor asChild>
          <div ref={boxRef} className={FIELD_BOX}>
            {pickedProduct && (
              <ProductIcon icon={pickedProduct.icon} color={pickedProduct.color} size="sm" />
            )}
            <CommandPrimitive.Input
              id={id}
              value={text}
              onValueChange={type}
              onFocus={focus}
              onClick={openUnlessPicked}
              onKeyDown={event => {
                if (event.key === 'Escape') setOpen(false)
                if (event.key === 'ArrowDown') setOpen(true)
              }}
              placeholder={placeholder}
              autoFocus={autoFocus}
              aria-label="Name"
              className={FIELD_INPUT}
            />
            {/* Its fate, plain in the field: reused, or new. */}
            {!searching && (pickedProduct || (typed && !open)) && (
              <Badge
                variant={pickedProduct ? 'secondary' : 'outline'}
                size="sm"
                className="shrink-0"
              >
                {pickedProduct ? 'Existing' : 'New'}
              </Badge>
            )}
            {searching && (
              <Loader2Icon
                aria-label="Searching"
                className="size-3.5 shrink-0 animate-spin text-muted-foreground"
              />
            )}
          </div>
        </PopoverAnchor>
        <PopoverContent
          align="start"
          className="w-[var(--radix-popover-trigger-width)] min-w-72 p-0"
          // Follows the field while the dialog it opens in still animates in.
          updatePositionStrategy="always"
          // The field keeps the focus: typing goes on while the list shows, and a click in it too.
          onOpenAutoFocus={event => event.preventDefault()}
          onMouseDown={event => event.preventDefault()}
          onInteractOutside={event => {
            if (boxRef.current?.contains(event.target as Node)) event.preventDefault()
          }}
        >
          <CommandList>
            {/* New first, so Enter creates it; reusing a product is the choice made. */}
            {typed && !exact && !pickedProduct && (
              <CommandGroup>
                <CommandItem value="__new__" onSelect={() => setOpen(false)} className="gap-2">
                  <PlusIcon size={14} className="text-muted-foreground" />
                  <span className="min-w-0 flex-1 truncate">
                    {createLabel} <span className="font-medium">“{typed}”</span>
                  </span>
                </CommandItem>
              </CommandGroup>
            )}
            {products.length > 0 && (
              <>
                {typed && !exact && !pickedProduct && <CommandSeparator />}
                <CommandGroup heading={typed ? 'Or reuse a product' : 'Reuse a product'}>
                  {products.map(item => {
                    const product = item.product!
                    return (
                      <CommandItem
                        key={product.id}
                        value={product.id}
                        onSelect={() => pick(item)}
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
                </CommandGroup>
              </>
            )}
            {!typed && products.length === 0 && (
              <p className="px-3 py-2.5 text-[13px] text-muted-foreground">
                {isFetching ? 'Loading…' : 'No products'}
              </p>
            )}
          </CommandList>
        </PopoverContent>
      </Popover>
    </Command>
  )
}
