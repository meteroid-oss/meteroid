import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { listInvoicingEntities } from '@/rpc/api/invoicingentities/v1/invoicingentities-InvoicingEntitiesService_connectquery'

/**
 * The logo shown as the workspace mark: the current tenant's default invoicing entity logo
 * (uploaded under Settings › Branding). Undefined when none is set, so the default mark shows.
 */
export const useWorkspaceLogoUrl = (): string | undefined => {
  const entities = useQuery(listInvoicingEntities).data?.entities ?? []
  const logoId = entities.find(e => e.isDefault)?.logoAttachmentId
  return logoId ? `${env.meteroidRestApiUri}/files/v1/logo/${logoId}` : undefined
}
