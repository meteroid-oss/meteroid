import { Button } from '@md/ui'
import { Link } from 'react-router'

import { trialRequestHref } from '@/features/help/topics'
import { useBasePath } from '@/hooks/useBasePath'
import { useIsCloud } from '@/hooks/useIsCloud'
import { usePermissions } from '@/hooks/usePermissions'

import type { FeatureProduct } from '@/rpc/api/features/v1/features_pb'

/** What opens a closed product: a trial request on Cloud, a license on a self-hosted instance. */
export const RequestTrialButton = ({
  product,
  size = 'sm',
}: {
  product?: FeatureProduct
  size?: 'sm' | 'md'
}) => {
  const basePath = useBasePath()
  const isCloud = useIsCloud()
  const canManageLicense = usePermissions().has('organization:manage')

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
