import { Button } from '@md/ui'
import { useState } from 'react'
import { Link } from 'react-router'

import { trialRequestHref } from '@/features/help/topics'
import { useBasePath } from '@/hooks/useBasePath'
import { useIsCloud } from '@/hooks/useIsCloud'
import { usePermissions } from '@/hooks/usePermissions'

import { RequestTrialDialog, useRequestChannel } from './RequestTrialForm'

import type { FeatureProduct } from '@/rpc/api/features/v1/features_pb'

/**
 * What opens a closed product: a trial request, sent to Meteroid on Cloud and through the
 * license on a licensed instance; a license on an unlicensed one.
 */
export const RequestTrialButton = ({
  product,
  features,
  size = 'sm',
}: {
  product?: FeatureProduct
  /** Feature codes asked for when no product names them. */
  features?: string[]
  size?: 'sm' | 'md'
}) => {
  const basePath = useBasePath()
  const isCloud = useIsCloud()
  const canManageLicense = usePermissions().has('organization:manage')
  const channel = useRequestChannel()
  const [open, setOpen] = useState(false)

  if (channel.send) {
    return (
      <>
        <Button size={size} onClick={() => setOpen(true)}>
          Request a trial
        </Button>
        {open && (
          <RequestTrialDialog
            product={product}
            features={features}
            send={channel.send}
            onClose={() => setOpen(false)}
          />
        )}
      </>
    )
  }
  if (channel.loading) return null
  if (isCloud === false) {
    return canManageLicense ? (
      <Button size={size} asChild>
        <Link to={`${basePath}/settings/license`}>Get a license</Link>
      </Button>
    ) : (
      <span className="text-xs text-muted-foreground">License required</span>
    )
  }
  return (
    <Button size={size} asChild>
      <Link to={trialRequestHref(basePath, product?.code)}>Request a trial</Link>
    </Button>
  )
}
