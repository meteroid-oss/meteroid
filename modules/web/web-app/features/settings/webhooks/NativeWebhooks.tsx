import { Button } from '@md/ui'
import { ArrowLeftIcon, PlusIcon } from 'lucide-react'
import { useState, type ReactNode } from 'react'
import { Link, useLocation, useNavigate } from 'react-router'
import { toast } from 'sonner'

import { ListPageHeader, ListPageLayout } from '@/components/layouts'
import { DetailPageSurface } from '@/components/layouts/DetailLayout'
import { DEVELOPERS_CRUMB } from '@/features/developers/DeveloperTabs'
import { EndpointDialog } from '@/features/settings/webhooks/EndpointDialog'
import { EndpointPage, type EndpointTab } from '@/features/settings/webhooks/EndpointPage'
import { EndpointsList } from '@/features/settings/webhooks/EndpointsList'
import { EventCatalogPage } from '@/features/settings/webhooks/EventCatalogPage'
import { SecretDialog, type SecretDialogState } from '@/features/settings/webhooks/SecretDialog'
import { SetupDialog } from '@/features/settings/webhooks/SetupDialog'
import { useWebhooks } from '@/features/settings/webhooks/useWebhooks'
import { useBasePath } from '@/hooks/useBasePath'
import { type WebhookEndpoint } from '@/rpc/api/webhooksout/v1/models_pb'
import { useConfirmationModal } from 'providers/ConfirmationProvider'

type View =
  { kind: 'list' } | { kind: 'endpoint'; id: string; tab?: EndpointTab } | { kind: 'catalog' }

/** developers/webhooks, developers/webhooks/endpoints/<id>[?tab=…], developers/webhooks/catalog */
const useView = (): View => {
  const { pathname, search } = useLocation()
  const endpoint = pathname.match(/\/webhooks\/endpoints\/([^/]+)\/?$/)
  if (endpoint) {
    const tab = new URLSearchParams(search).get('tab')
    return {
      kind: 'endpoint',
      id: endpoint[1],
      tab: tab === 'testing' || tab === 'advanced' ? tab : undefined,
    }
  }
  if (/\/webhooks\/catalog\/?$/.test(pathname)) return { kind: 'catalog' }
  return { kind: 'list' }
}

export const NativeWebhooks = () => {
  const view = useView()
  const navigate = useNavigate()
  const basePath = useBasePath()
  const { endpoints, isLoading, update, archive, rotateSecret, upgradeApiVersion } = useWebhooks()
  const confirm = useConfirmationModal()

  const [dialogOpen, setDialogOpen] = useState(false)
  const [editing, setEditing] = useState<WebhookEndpoint | undefined>(undefined)
  const [secretDialog, setSecretDialog] = useState<SecretDialogState | null>(null)
  const [settingUp, setSettingUp] = useState<WebhookEndpoint | null>(null)

  // Relative to the page's route, which renders its subpages in place.
  const toList = () => navigate('.')
  const toEndpoint = (id: string, tab?: EndpointTab) =>
    navigate(tab ? `endpoints/${id}?tab=${tab}` : `endpoints/${id}`)

  const openEditor = (endpoint?: WebhookEndpoint) => {
    setEditing(endpoint)
    setDialogOpen(true)
  }

  const toggleDisabled = (endpoint: WebhookEndpoint) =>
    update.mutate(
      { id: endpoint.id, disabled: !endpoint.disabled },
      {
        onSuccess: () =>
          toast.success(endpoint.disabled ? 'Endpoint enabled' : 'Endpoint disabled'),
        onError: e => toast.error(e.message),
      }
    )

  const confirmRotate = (endpoint: WebhookEndpoint) =>
    confirm(
      () =>
        rotateSecret.mutate(
          { id: endpoint.id },
          {
            onSuccess: res =>
              setSecretDialog({
                endpointId: endpoint.id,
                secret: res.secret,
                title: 'New signing secret',
                description:
                  'Copy it now. The previous secret keeps signing for 24 hours so you can roll over without dropping events.',
              }),
            onError: e => toast.error(e.message),
          }
        ),
      {
        header: 'Rotate signing secret',
        message: `Rotate the secret for ${endpoint.url}? The current secret stays valid for 24 hours, then stops signing.`,
      },
      { buttonLabel: 'Rotate secret' }
    )

  const confirmUpgrade = (endpoint: WebhookEndpoint) =>
    confirm(
      () =>
        upgradeApiVersion.mutate(
          { id: endpoint.id },
          {
            onSuccess: () => toast.success('Payloads upgraded to API v2'),
            onError: e => toast.error(e.message),
          }
        ),
      {
        header: 'Upgrade payloads to API v2',
        message: `The payloads ${endpoint.url} receives change shape from its next event: each event becomes an envelope (id, type, created_at, api_version, data) whose data is the resource as API v2 reads it. Update your handler first. Events already queued keep their current shape.`,
      },
      { buttonLabel: 'Upgrade payloads' }
    )

  const confirmRemove = (endpoint: WebhookEndpoint) =>
    confirm(
      () =>
        archive.mutate(
          { id: endpoint.id },
          {
            onSuccess: () => {
              toast.success('Endpoint removed')
              if (view.kind === 'endpoint') toList()
            },
            onError: e => toast.error(e.message),
          }
        ),
      {
        header: 'Remove endpoint',
        message: `Remove ${endpoint.url}? Pending deliveries are dropped and it stops receiving events.`,
      },
      { buttonLabel: 'Remove endpoint' }
    )

  const revealSecret = (endpoint: WebhookEndpoint) =>
    setSecretDialog({
      endpointId: endpoint.id,
      title: 'Signing secret',
      description:
        'Verify the webhook-signature header with this secret. Never expose it client-side.',
    })

  const setupPending = endpoints.some(e => e.needsSetup)
  const addButton = (
    <Button
      size="sm"
      hasIcon
      variant={setupPending ? 'secondary' : 'primary'}
      onClick={() => openEditor()}
    >
      <PlusIcon size={14} /> Add endpoint
    </Button>
  )

  let page: ReactNode
  if (view.kind === 'list') {
    page = (
      <ListPageLayout
        title="Webhooks"
        breadcrumbs={[DEVELOPERS_CRUMB]}
        actions={
          <>
            <Button variant="secondary" size="sm" asChild>
              <Link to="catalog">Event catalog</Link>
            </Button>
            {addButton}
          </>
        }
        toolbar={
          <span className="truncate pl-2 text-[13px] text-muted-foreground">
            Send signed billing events to your systems. Each endpoint has its own signing secret and
            delivery log.
          </span>
        }
      >
        <EndpointsList
          endpoints={endpoints}
          isLoading={isLoading}
          onOpen={endpoint => toEndpoint(endpoint.id)}
          onAdd={() => openEditor()}
          onEdit={openEditor}
          onSetUp={setSettingUp}
          onToggleDisabled={toggleDisabled}
          onRemove={confirmRemove}
        />
      </ListPageLayout>
    )
  } else {
    const endpoint = view.kind === 'endpoint' ? endpoints.find(e => e.id === view.id) : undefined
    let content: ReactNode
    if (view.kind === 'catalog') {
      content = (
        <EventCatalogPage hasV1Endpoints={endpoints.some(endpoint => endpoint.v1Payloads)} />
      )
    } else if (endpoint) {
      content = (
        <EndpointPage
          key={`${endpoint.id}-${view.tab ?? 'overview'}`}
          endpoint={endpoint}
          initialTab={view.tab}
          onEdit={() => openEditor(endpoint)}
          onSetUp={() => setSettingUp(endpoint)}
          onRevealSecret={() => revealSecret(endpoint)}
          onRotateSecret={() => confirmRotate(endpoint)}
          onToggleDisabled={() => toggleDisabled(endpoint)}
          onUpgradeApiVersion={() => confirmUpgrade(endpoint)}
          onRemove={() => confirmRemove(endpoint)}
        />
      )
    } else if (!isLoading) {
      content = (
        <div className="space-y-3">
          <Button variant="ghost" size="sm" hasIcon className="-ml-2" onClick={toList}>
            <ArrowLeftIcon size={14} /> Webhooks
          </Button>
          <p className="text-sm text-muted-foreground">This endpoint no longer exists.</p>
        </div>
      )
    }
    page = (
      <div data-full-bleed className="flex min-h-0 flex-1 flex-col">
        <ListPageHeader
          title={view.kind === 'catalog' ? 'Event catalog' : 'Endpoint'}
          breadcrumbs={[
            DEVELOPERS_CRUMB,
            { label: 'Webhooks', to: `${basePath}/developers/webhooks` },
          ]}
          actions={view.kind === 'catalog' ? addButton : undefined}
        />
        {/* On the page surface, as the other Developers pages. */}
        <DetailPageSurface>
          <div className="mx-auto w-full max-w-[1170px] px-6 pb-8 pt-8">{content}</div>
        </DetailPageSurface>
      </div>
    )
  }

  return (
    <>
      {page}

      <EndpointDialog
        open={dialogOpen}
        onOpenChange={setDialogOpen}
        editing={editing}
        onCreated={(endpointId, secret) =>
          setSecretDialog({
            endpointId,
            secret,
            title: 'Endpoint added',
            description:
              "Copy the signing secret now. You can reveal it again from the endpoint's Advanced tab.",
            action: {
              label: 'Send a test event',
              onClick: () => toEndpoint(endpointId, 'testing'),
            },
            onDismiss: () => toEndpoint(endpointId),
          })
        }
      />

      <SecretDialog state={secretDialog} onClose={() => setSecretDialog(null)} />

      {settingUp && (
        <SetupDialog
          endpoint={settingUp}
          onClose={() => setSettingUp(null)}
          onEditAll={endpoint => {
            setSettingUp(null)
            openEditor(endpoint)
          }}
        />
      )}
    </>
  )
}
