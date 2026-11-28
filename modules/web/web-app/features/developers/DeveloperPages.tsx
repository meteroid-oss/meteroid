import { ReactNode } from 'react'

import { ListPageHeader, TenantPageLayout } from '@/components/layouts'
import { DEVELOPERS_CRUMB, DeveloperTabs } from '@/features/developers/DeveloperTabs'
import { ApiKeysTab } from '@/features/settings/tabs/ApiKeysTab'
import { WebhooksTab } from '@/features/settings/tabs/WebhooksTab'

const DeveloperPage = ({ title, children }: { title: string; children: ReactNode }) => (
  <TenantPageLayout>
    <ListPageHeader title={title} breadcrumbs={[DEVELOPERS_CRUMB]} tabs={<DeveloperTabs />} />
    <div className="w-full max-w-4xl px-4 pb-6">{children}</div>
  </TenantPageLayout>
)

/** `developers/webhooks`, its endpoints (`endpoints/:id`) and its event catalog (`catalog`). */
export const WebhooksPage = () => (
  <DeveloperPage title="Webhooks">
    <WebhooksTab />
  </DeveloperPage>
)

/** `developers/api-keys` */
export const ApiKeysPage = () => (
  <DeveloperPage title="API keys">
    <ApiKeysTab />
  </DeveloperPage>
)
