import { ConnectError } from '@connectrpc/connect'
import { Tooltip, TooltipContent, TooltipTrigger } from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { format } from 'date-fns'
import { Link } from 'react-router'
import { toast } from 'sonner'

import {
  SandboxRestoreBlocked,
  useCancelTenantDeletion,
  usePendingDeletionTenants,
} from '@/features/settings/PendingDeletionTenants'
import { useBasePath } from '@/hooks/useBasePath'
import { usePermissions } from '@/hooks/usePermissions'
import { useMutation, useQuery } from '@/lib/connectrpc'
import { listApiTokens } from '@/rpc/api/apitokens/v1/apitokens-ApiTokensService_connectquery'
import { ApiTokenKind } from '@/rpc/api/apitokens/v1/models_pb'
import { TenantEnvironmentEnum, TenantStatusEnum } from '@/rpc/api/tenants/v1/models_pb'
import { resumeTenant } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

const BANNER_CLASS =
  'fixed inset-x-0 top-0 z-30 grid h-(--env-banner-height) grid-cols-[minmax(0,1fr)_minmax(0,710px)_minmax(0,1fr)] items-center gap-4 bg-[#15434c] px-4 text-[13px] font-medium tracking-[-0.13px] text-[#86f5ff]'

const BANNER_ACTION_CLASS =
  'text-[#fafafa] underline underline-offset-2 hover:text-white disabled:cursor-default disabled:no-underline disabled:opacity-60'

const environmentLabels: Record<TenantEnvironmentEnum, string> = {
  [TenantEnvironmentEnum.PRODUCTION]: 'Production',
  [TenantEnvironmentEnum.STAGING]: 'Staging',
  [TenantEnvironmentEnum.QA]: 'QA',
  [TenantEnvironmentEnum.DEVELOPMENT]: 'Development',
  [TenantEnvironmentEnum.SANDBOX]: 'Sandbox',
  [TenantEnvironmentEnum.DEMO]: 'Demo',
}

/**
 * Strip across the top of the app in a non-production environment, or with the status of a tenant
 * that is not active. Rendered `fixed`: while it is on the page, the tenant layout's wrapper sets
 * `--env-banner-height` (see router/tenant) and the sidebar and content shift down by it.
 */
export const EnvironmentBanner = ({
  environment,
  tenantId,
  status,
}: {
  environment: TenantEnvironmentEnum | undefined
  tenantId?: string
  status?: TenantStatusEnum
}) => {
  if (tenantId && status !== undefined && status !== TenantStatusEnum.ACTIVE) {
    return <TenantStatusBanner tenantId={tenantId} status={status} />
  }
  if (environment === undefined || environment === TenantEnvironmentEnum.PRODUCTION) {
    return null
  }

  return (
    <div data-env-banner role="status" className={BANNER_CLASS}>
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
  const canReadKeys = usePermissions().has('developers:read')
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

const TenantStatusBanner = ({
  tenantId,
  status,
}: {
  tenantId: string
  status: TenantStatusEnum
}) => {
  const queryClient = useQueryClient()
  const canResume = usePermissions().has('settings:manage')
  const pending = usePendingDeletionTenants().find(p => p.tenant?.id === tenantId)
  const restoreMut = useCancelTenantDeletion({ openOnSuccess: true })
  const resumeMut = useMutation(resumeTenant, {
    onSuccess: () => queryClient.invalidateQueries(),
    onError: (err: Error) =>
      toast.error(ConnectError.from(err).rawMessage || 'Failed to resume the tenant'),
  })

  const deletion = status === TenantStatusEnum.PENDING_DELETION
  const resumable = status === TenantStatusEnum.PAUSED || status === TenantStatusEnum.ARCHIVED
  const label = deletion
    ? pending
      ? `Pending deletion · Restorable until ${format(new Date(pending.restorableUntil), 'MMM d, p')}`
      : 'Pending deletion'
    : status === TenantStatusEnum.PAUSED
      ? 'Paused'
      : status === TenantStatusEnum.ARCHIVED
        ? 'Archived'
        : 'Marked for deletion'

  return (
    <div data-env-banner role="status" className={BANNER_CLASS}>
      <span className="truncate">{label}</span>
      <span />
      <span className="justify-self-end">
        {deletion && pending && (
          <Tooltip>
            <TooltipTrigger asChild>
              <span>
                <button
                  type="button"
                  className={BANNER_ACTION_CLASS}
                  disabled={restoreMut.isPending || pending.activeSandbox !== undefined}
                  onClick={() => restoreMut.mutate({ tenantId })}
                >
                  Restore
                </button>
              </span>
            </TooltipTrigger>
            {pending.activeSandbox && (
              <TooltipContent>
                <SandboxRestoreBlocked activeSandbox={pending.activeSandbox} />
              </TooltipContent>
            )}
          </Tooltip>
        )}
        {resumable && canResume && (
          <button
            type="button"
            className={BANNER_ACTION_CLASS}
            disabled={resumeMut.isPending}
            onClick={() => resumeMut.mutate({ tenantId })}
          >
            Resume
          </button>
        )}
      </span>
    </div>
  )
}
