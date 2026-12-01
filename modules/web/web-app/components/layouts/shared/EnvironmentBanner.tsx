import { Link } from 'react-router'

import { useBasePath } from '@/hooks/useBasePath'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { listApiTokens } from '@/rpc/api/apitokens/v1/apitokens-ApiTokensService_connectquery'
import { ApiTokenKind } from '@/rpc/api/apitokens/v1/models_pb'
import { TenantEnvironmentEnum } from '@/rpc/api/tenants/v1/models_pb'

const environmentLabels: Record<TenantEnvironmentEnum, string> = {
  [TenantEnvironmentEnum.PRODUCTION]: 'Production',
  [TenantEnvironmentEnum.STAGING]: 'Staging',
  [TenantEnvironmentEnum.QA]: 'QA',
  [TenantEnvironmentEnum.DEVELOPMENT]: 'Development',
  [TenantEnvironmentEnum.SANDBOX]: 'Sandbox',
  [TenantEnvironmentEnum.DEMO]: 'Demo',
}

/**
 * Strip across the top of the app in a non-production environment. Rendered `fixed`: while it is
 * on the page, the tenant layout's wrapper sets `--env-banner-height` (see router/tenant) and the
 * sidebar and content shift down by it.
 */
export const EnvironmentBanner = ({
  environment,
}: {
  environment: TenantEnvironmentEnum | undefined
}) => {
  if (environment === undefined || environment === TenantEnvironmentEnum.PRODUCTION) {
    return null
  }

  return (
    <div
      data-env-banner
      role="status"
      className="fixed inset-x-0 top-0 z-30 grid h-(--env-banner-height) grid-cols-[minmax(0,1fr)_minmax(0,710px)_minmax(0,1fr)] items-center gap-4 bg-[#15434c] px-4 text-[13px] font-medium tracking-[-0.13px] text-[#86f5ff]"
    >
      <span className="truncate">{environmentLabels[environment] ?? 'Test'}</span>
      <p className="hidden truncate text-center md:block">
        <EnvironmentLine environment={environment} />
      </p>
    </div>
  )
}

const EnvironmentLine = ({ environment }: { environment: TenantEnvironmentEnum }) => {
  switch (environment) {
    case TenantEnvironmentEnum.DEVELOPMENT:
      return <DevelopmentLine />
    case TenantEnvironmentEnum.SANDBOX:
    case TenantEnvironmentEnum.DEMO:
      return <>Every product is unlocked here, with sample data.</>
    case TenantEnvironmentEnum.QA:
      return <>This is your QA environment.</>
    default:
      return <>This is your {environmentLabels[environment]?.toLowerCase()} environment.</>
  }
}

const DevelopmentLine = () => {
  const basePath = useBasePath()
  const canReadKeys = usePermissions().has('settings:read')
  // Shares its cache with the API keys page, which refreshes it on each change.
  const tokens = useQuery(listApiTokens, undefined, { enabled: canReadKeys })
  const hasSecretKey = tokens.data?.apiTokens.some(t => t.kind === ApiTokenKind.SECRET)

  return (
    <>
      Build and test your Meteroid integration here.
      {hasSecretKey === false && (
        <>
          {' '}
          <Link
            to={`${basePath}/developers/api-keys`}
            className="text-[#fafafa] underline underline-offset-2 hover:text-white"
          >
            Integrate
          </Link>
        </>
      )}
    </>
  )
}
