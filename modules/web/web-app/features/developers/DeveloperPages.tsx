import { TenantPageLayout } from '@/components/layouts'
import { ApiKeysTab } from '@/features/settings/tabs/ApiKeysTab'
import { WebhooksTab } from '@/features/settings/tabs/WebhooksTab'

/** `developers/webhooks`, its endpoints (`endpoints/:id`) and its event catalog (`catalog`). */
export const WebhooksPage = () => (
  <TenantPageLayout>
    <WebhooksTab />
  </TenantPageLayout>
)

/** `developers/api-keys` */
export const ApiKeysPage = () => (
  <TenantPageLayout>
    <ApiKeysTab />
  </TenantPageLayout>
)
