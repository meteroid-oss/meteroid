import { Badge, Button, Popover, PopoverContent, PopoverTrigger } from '@md/ui'
import { FlaskConical } from 'lucide-react'
import { Link } from 'react-router'

import { productPath, useSandboxPath } from '@/components/locked/sandbox'
import { useBasePath } from '@/hooks/useBasePath'
import { useFeaturesQuery, useGate, useGateProduct } from '@/hooks/useEntitlement'

import { RequestTrialButton } from './RequestTrialButton'

import type { GateState } from '@/hooks/useEntitlement'
import type { ReactElement } from 'react'

/** A high-intent action's gate: open when held or already in use, else locked unless unlisted. */
export const useIntentGate = (gate: string, inUse = false): GateState => {
  const state = useGate(gate, { upsell: true })
  return inUse ? 'open' : state
}

/**
 * A high-intent action behind a gate, rendered as if held: `children(true)` acts; locked,
 * `children(false)` opens the product's upsell instead, so it must not act. Hidden, nothing.
 * Before the gate is known, `children(false)` without the upsell: inert.
 */
export const IntentUpsell = ({
  gate,
  title,
  inUse,
  sandboxPath,
  children,
}: {
  gate: string
  /** The action's feature, as the catalog names it. */
  title: string
  inUse?: boolean
  /** Tenant-relative page to try it on in the sandbox; its home when unset. */
  sandboxPath?: string
  children: (held: boolean) => ReactElement
}) => {
  const { isLoading } = useFeaturesQuery()
  const state = useIntentGate(gate, inUse)
  if (state === 'open') return children(true)
  if (isLoading) return children(false)
  if (state === 'hidden') return null
  return (
    <Popover>
      <PopoverTrigger asChild>{children(false)}</PopoverTrigger>
      <UpsellContent gate={gate} title={title} sandboxPath={sandboxPath} />
    </Popover>
  )
}

const UpsellContent = ({
  gate,
  title,
  sandboxPath,
}: {
  gate: string
  title: string
  sandboxPath?: string
}) => {
  const basePath = useBasePath()
  const product = useGateProduct([gate])
  const sandbox = useSandboxPath(sandboxPath)

  return (
    <PopoverContent align="start" aria-label={title} className="flex w-[300px] flex-col gap-3">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[13px] font-medium">{title}</span>
        {product && (
          <Badge variant="secondary" size="sm">
            {product.name}
          </Badge>
        )}
      </div>
      <div className="flex flex-wrap gap-2">
        {sandbox && (
          <Button size="sm" hasIcon asChild>
            <Link to={sandbox}>
              <FlaskConical size={14} />
              Try in sandbox
            </Link>
          </Button>
        )}
        {product ? (
          <Button size="sm" variant="outline" asChild>
            <Link to={`${basePath}/${productPath(product.code)}`}>About {product.name}</Link>
          </Button>
        ) : (
          <RequestTrialButton />
        )}
      </div>
    </PopoverContent>
  )
}
