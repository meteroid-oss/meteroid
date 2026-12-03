import {
  Button,
  FieldLabel,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
} from '@md/ui'
import { useEffect, useMemo, useState } from 'react'
import { toast } from 'sonner'

import { EventTypeSelect } from '@/features/settings/webhooks/EventTypeSelect'
import {
  type HeaderDraft,
  HeadersEditor,
  draftsFrom,
  headersError,
  toHeaderInputs,
} from '@/features/settings/webhooks/HeadersEditor'
import { useWebhooks } from '@/features/settings/webhooks/useWebhooks'
import { useTenant } from '@/hooks/useTenant'
import { TenantEnvironmentEnum } from '@/rpc/api/tenants/v1/models_pb'
import { type WebhookEndpoint } from '@/rpc/api/webhooksout/v1/models_pb'

interface Props {
  open: boolean
  onOpenChange: (open: boolean) => void
  editing?: WebhookEndpoint
  onCreated: (endpointId: string, secret: string) => void
}

// `default`: the server picks v1 while every endpoint the tenant ever had is on v1, else latest.
type PayloadChoice = 'default' | 'v1' | 'latest'

const isValidUrl = (raw: string) => {
  try {
    const url = new URL(raw)
    return url.protocol === 'https:' || url.protocol === 'http:'
  } catch {
    return false
  }
}

export const EndpointDialog = ({ open, onOpenChange, editing, onCreated }: Props) => {
  const { create, update, endpoints } = useWebhooks()
  const { tenant } = useTenant()
  // Production endpoints get real data: no public test inbox suggested there.
  const suggestTestInbox = tenant != null && tenant.environment !== TenantEnvironmentEnum.PRODUCTION
  const isEdit = editing != null

  const [url, setUrl] = useState('')
  const [description, setDescription] = useState('')
  const [allEvents, setAllEvents] = useState(true)
  const [eventTypes, setEventTypes] = useState<string[]>([])
  const [headers, setHeaders] = useState<HeaderDraft[]>([])
  const [payloads, setPayloads] = useState<PayloadChoice>('default')
  const defaultIsV1 = endpoints.length > 0 && endpoints.every(endpoint => endpoint.v1Payloads)

  useEffect(() => {
    if (!open) return
    setUrl(editing?.url ?? '')
    setDescription(editing?.description ?? '')
    setAllEvents(editing == null || editing.eventTypes.length === 0)
    setEventTypes(editing?.eventTypes ?? [])
    setHeaders(draftsFrom(editing?.headers ?? []))
    setPayloads('default')
  }, [open, editing])

  // What the panel opened with, to ask before closing over changes.
  const initial = useMemo(
    () =>
      JSON.stringify({
        url: editing?.url ?? '',
        description: editing?.description ?? '',
        allEvents: editing == null || editing.eventTypes.length === 0,
        eventTypes: editing?.eventTypes ?? [],
        headers: toHeaderInputs(draftsFrom(editing?.headers ?? [])),
        payloads: 'default',
      }),
    [editing]
  )
  const dirty =
    JSON.stringify({
      url,
      description,
      allEvents,
      eventTypes,
      headers: toHeaderInputs(headers),
      payloads,
    }) !== initial

  const trimmedUrl = url.trim()
  const urlTouched = trimmedUrl.length > 0
  const headerProblem = headersError(headers)
  const canSubmit =
    isValidUrl(trimmedUrl) &&
    (allEvents || eventTypes.length > 0) &&
    headerProblem === null &&
    !create.isPending &&
    !update.isPending

  const submit = () => {
    if (!canSubmit) return
    const selected = allEvents ? [] : eventTypes
    const desc = description.trim() === '' ? undefined : description.trim()

    if (isEdit && editing) {
      update.mutate(
        {
          id: editing.id,
          url: trimmedUrl,
          description: desc,
          eventTypes: { eventTypes: selected },
          headers: { headers: toHeaderInputs(headers) },
          // Setting up a migrated endpoint means it should start receiving events.
          disabled: editing.needsSetup ? false : undefined,
        },
        {
          onSuccess: () => {
            toast.success(editing.needsSetup ? 'Endpoint enabled' : 'Endpoint updated')
            onOpenChange(false)
          },
          onError: e => toast.error(e.message),
        }
      )
      return
    }

    create.mutate(
      {
        url: trimmedUrl,
        description: desc,
        eventTypes: selected,
        headers: toHeaderInputs(headers),
        v1Payloads: payloads === 'default' ? undefined : payloads === 'v1',
      },
      {
        onSuccess: res => {
          onOpenChange(false)
          if (res.endpoint) onCreated(res.endpoint.id, res.secret)
        },
        onError: e => toast.error(e.message),
      }
    )
  }

  return (
    <SidePanel open={open} onOpenChange={onOpenChange} size="md" dirty={dirty}>
      <form
        className="flex min-h-0 w-full flex-1 flex-col"
        onSubmit={event => {
          event.preventDefault()
          submit()
        }}
      >
        <SidePanelHeader
          title={isEdit ? 'Edit endpoint' : 'Add webhook endpoint'}
          description="We POST a signed JSON event to this URL for every event you choose."
        />
        <SidePanelBody>
          <SidePanelSection title="Endpoint">
            <div className="space-y-1.5">
              <FieldLabel htmlFor="webhook-url">Endpoint URL</FieldLabel>
              <Input
                id="webhook-url"
                value={url}
                onChange={e => setUrl(e.target.value)}
                placeholder="https://example.com/hooks/meteroid"
              />
              {urlTouched && !isValidUrl(trimmedUrl) && (
                <p className="text-xs text-destructive">Enter a valid http(s) URL.</p>
              )}
              {trimmedUrl.toLowerCase().startsWith('http://') && (
                <p className="text-xs text-muted-foreground">
                  Use an https:// URL: events carry billing and customer data. Plain http is only
                  accepted on instances set up for local development. To receive events on your own
                  machine, expose it through a tunnel (ngrok, Cloudflare Tunnel…) and use its https
                  URL.
                </p>
              )}
              {suggestTestInbox && !isEdit && !urlTouched && (
                <p className="text-xs text-muted-foreground">
                  No server yet? Create a temporary inbox on{' '}
                  <a
                    href="https://webhook.site"
                    target="_blank"
                    rel="noreferrer"
                    className="underline underline-offset-2 hover:text-foreground"
                  >
                    webhook.site
                  </a>{' '}
                  and paste its URL here. Anyone with that link can read what we send, so use it
                  with test data only.
                </p>
              )}
            </div>

            <div className="space-y-1.5">
              <FieldLabel htmlFor="webhook-description">Description (optional)</FieldLabel>
              <Input
                id="webhook-description"
                value={description}
                onChange={e => setDescription(e.target.value)}
                placeholder="Billing events to our ERP"
              />
            </div>
          </SidePanelSection>
          <SidePanelSection title="Events">
            <div className="space-y-1.5">
              <FieldLabel>Event types</FieldLabel>
              <EventTypeSelect
                allEvents={allEvents}
                onAllEventsChange={setAllEvents}
                v1Payloads={
                  editing
                    ? editing.v1Payloads
                    : payloads === 'v1' || (payloads === 'default' && defaultIsV1)
                }
                value={eventTypes}
                onChange={setEventTypes}
              />
            </div>

            {!isEdit && (
              <div className="space-y-1.5">
                <FieldLabel>Payload version</FieldLabel>
                <Select
                  value={payloads}
                  onValueChange={value => setPayloads(value as PayloadChoice)}
                >
                  <SelectTrigger>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="default">
                      {defaultIsV1 ? 'As your other endpoints (API v1)' : 'As your other endpoints'}
                    </SelectItem>
                    <SelectItem value="v1">API v1 payloads</SelectItem>
                    <SelectItem value="latest">Latest (API v2 envelopes)</SelectItem>
                  </SelectContent>
                </Select>
              </div>
            )}
          </SidePanelSection>
          <SidePanelSection title="Delivery">
            <div className="space-y-1.5">
              <FieldLabel>Custom headers (optional)</FieldLabel>
              <p className="text-xs text-muted-foreground">
                Sent with every delivery, e.g. an API key your receiver checks.
              </p>
              <HeadersEditor value={headers} onChange={setHeaders} />
              {headers.length > 0 && headerProblem && (
                <p className="text-xs text-destructive">{headerProblem}</p>
              )}
            </div>
          </SidePanelSection>
        </SidePanelBody>

        <SidePanelFooter>
          <SidePanelCancel />
          <Button
            type="submit"
            variant="primary"
            size="sm"
            data-panel-primary
            disabled={!canSubmit || (isEdit && !dirty && !editing?.needsSetup)}
          >
            {isEdit ? 'Save changes' : 'Add endpoint'}
          </Button>
        </SidePanelFooter>
      </form>
    </SidePanel>
  )
}
