import { menuItem } from '@ui/components/ui/menu-styles'
import {
  Button,
  Popover,
  PopoverContent,
  PopoverTrigger,
  SidebarGroup,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  cn,
} from '@ui/index'
import { FlaskConical, Package, Plus } from 'lucide-react'
import { useState } from 'react'
import { Link, useLocation } from 'react-router'

import { NavItemIcon } from '@/components/layouts/TenantLayout/components/NavMain'
import { missingProducts } from '@/components/locked/products'
import { productPath, useSandboxPath } from '@/components/locked/sandbox'
import { slotItems } from '@/edition'
import { useBasePath } from '@/hooks/useBasePath'
import { useFeaturesQuery } from '@/hooks/useEntitlement'

const ROW = cn(
  menuItem,
  'flex select-none items-center px-2 outline-none hover:before:opacity-100 hover:before:scale-100 focus-visible:before:opacity-100 focus-visible:before:scale-100'
)

/** The last entry of the main nav: the products the organization does not hold yet. */
export const NavMore = () => {
  const { pathname } = useLocation()
  const basePath = useBasePath()
  const { data } = useFeaturesQuery()
  const sandboxPath = useSandboxPath()
  const [open, setOpen] = useState(false)
  const entries = slotItems('products')
  // Without a module owning a product (the open-source edition), there is nothing to offer.
  const offers = entries.length > 0 ? missingProducts(data?.entitlements) : []
  if (offers.length === 0) return null

  const active = pathname.startsWith(`${basePath}/${productPath('')}`)

  return (
    <SidebarGroup>
      <SidebarMenu>
        <SidebarMenuItem>
          <Popover open={open} onOpenChange={setOpen}>
            <PopoverTrigger asChild>
              <SidebarMenuButton
                tooltip="More"
                isActive={active || open}
                className="group/nav cursor-pointer"
              >
                <NavItemIcon icon={Plus} active={active || open} />
                <span>More</span>
              </SidebarMenuButton>
            </PopoverTrigger>
            <PopoverContent side="right" align="end" sideOffset={8} className="w-[340px] p-1.5">
              <nav aria-label="More" className="flex flex-col gap-0.5">
                {offers.map(({ product }) => {
                  const Icon = entries.find(e => e.product === product.code)?.icon ?? Package
                  return (
                    <Link
                      key={product.code}
                      to={`${basePath}/${productPath(product.code)}`}
                      onClick={() => setOpen(false)}
                      className={ROW}
                    >
                      <Icon />
                      <span className="truncate">{product.name}</span>
                    </Link>
                  )
                })}
              </nav>
              {sandboxPath && (
                <div className="mt-1 border-t pt-1.5">
                  <Button variant="ghost" size="sm" hasIcon asChild>
                    <Link to={sandboxPath} onClick={() => setOpen(false)}>
                      <FlaskConical size={14} />
                      Try in sandbox
                    </Link>
                  </Button>
                </div>
              )}
            </PopoverContent>
          </Popover>
        </SidebarMenuItem>
      </SidebarMenu>
    </SidebarGroup>
  )
}
