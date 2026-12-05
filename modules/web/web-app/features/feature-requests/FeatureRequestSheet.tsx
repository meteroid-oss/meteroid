import {
  Button,
  Checkbox,
  DatePicker,
  Input,
  Label,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
  Skeleton,
  Switch,
  Textarea,
} from '@md/ui'
import { ReactNode, useState } from 'react'
import { Link } from 'react-router'
import { toast } from 'sonner'

import { useMembers } from '@/features/accounts/hooks/useMembers'
import { useBasePath } from '@/hooks/useBasePath'
import { usePermissions } from '@/hooks/usePermissions'
import { useMutation, useQuery } from '@/lib/connectrpc'
import {
  getFeatureRequest,
  resolveFeatureRequest,
} from '@/rpc/api/featurerequests/v1/featurerequests-FeatureRequestsService_connectquery'
import { FeatureRequestStatus } from '@/rpc/api/featurerequests/v1/models_pb'

import {
  SOURCE,
  type GrantDraft,
  actorLabel,
  grantDrafts,
  isFeature,
  itemAsk,
  itemName,
  resolveRequest,
} from './model'
import { StatusBadge, dateTime, day } from './parts'
import { useInvalidateFeatureRequests } from './useInvalidateFeatureRequests'

import type { FeatureRequest, FeatureRequestItem } from '@/rpc/api/featurerequests/v1/models_pb'

type Mode = 'view' | 'accept' | 'decline'

/** A feature request: what was asked, and accepting or declining it while it is open. */
export const FeatureRequestSheet = ({
  id,
  initial,
  onClose,
}: {
  id: string
  /** The row it was opened from, shown until the request loads. */
  initial?: FeatureRequest
  onClose: () => void
}) => {
  const query = useQuery(getFeatureRequest, { id })
  const request = query.data?.request ?? initial
  const canManage = usePermissions().has('customers:manage')
  const [mode, setMode] = useState<Mode>('view')
  const open = request?.status === FeatureRequestStatus.OPEN

  return (
    <SidePanel open onOpenChange={next => !next && onClose()} size="md" dirty={mode !== 'view'}>
      {!request ? (
        <>
          <SidePanelHeader title="Feature request" />
          <SidePanelBody className="flex flex-col gap-3 pt-5">
            {query.error ? (
              <span className="text-sm text-destructive">{query.error.rawMessage}</span>
            ) : (
              <>
                <Skeleton className="h-5 w-48" />
                <Skeleton className="h-16 w-full" />
              </>
            )}
          </SidePanelBody>
        </>
      ) : mode === 'view' ? (
        <>
          <SidePanelHeader
            title={`Request from ${request.customerName}`}
            tag={<StatusBadge status={request.status} />}
          />
          <SidePanelBody>
            <RequestDetails request={request} />
          </SidePanelBody>
          <SidePanelFooter>
            <SidePanelCancel>Close</SidePanelCancel>
            {open && canManage && (
              <>
                <Button variant="secondary" size="sm" onClick={() => setMode('decline')}>
                  Decline
                </Button>
                <Button variant="primary" size="sm" onClick={() => setMode('accept')}>
                  Accept
                </Button>
              </>
            )}
          </SidePanelFooter>
        </>
      ) : (
        <ResolveForm
          request={request}
          mode={mode}
          onBack={() => setMode('view')}
          onDone={() => setMode('view')}
        />
      )}
    </SidePanel>
  )
}

const Row = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex items-baseline justify-between gap-4 text-[13px]">
    <span className="shrink-0 text-muted-foreground">{label}</span>
    <span className="min-w-0 truncate text-right">{children}</span>
  </div>
)

const Mono = ({ children }: { children: ReactNode }) => (
  <span className="font-mono text-xs">{children}</span>
)

const RequestDetails = ({ request }: { request: FeatureRequest }) => {
  const basePath = useBasePath()
  const { byId } = useMembers()
  const memberName = (userId: string) => byId.get(userId)?.displayName
  const recorder = actorLabel(request.createdBy, memberName)
  const requester = request.requestedBy ?? recorder
  const resolved = request.status !== FeatureRequestStatus.OPEN
  const resolver = actorLabel(request.resolvedBy, memberName)

  return (
    <>
      <SidePanelSection>
        <Row label="Customer">
          <Link
            to={`${basePath}/customers/${request.customerId}`}
            className="underline-offset-2 hover:underline"
          >
            {request.customerName}
          </Link>
        </Row>
        <Row label="Source">{SOURCE[request.source]}</Row>
        {requester && <Row label="Requested by">{requester}</Row>}
        {request.requestedBy && recorder && <Row label="Recorded by">{recorder}</Row>}
        <Row label="Created">{dateTime(request.createdAt)}</Row>
        {request.subscriptionId && (
          <Row label="Subscription">
            <Link
              to={`${basePath}/subscriptions/${request.subscriptionId}`}
              className="underline-offset-2 hover:underline"
            >
              <Mono>{request.subscriptionId}</Mono>
            </Link>
          </Row>
        )}
        {request.resourceId && (
          <Row label="Resource">
            <Mono>{request.resourceId}</Mono>
          </Row>
        )}
        {request.licenseId && (
          <Row label="License">
            <Mono>{request.licenseId}</Mono>
          </Row>
        )}
      </SidePanelSection>

      {request.message && (
        <SidePanelSection title="Message">
          <p className="whitespace-pre-wrap text-[13px]">{request.message}</p>
        </SidePanelSection>
      )}

      <SidePanelSection title="Requested">
        <div className="flex flex-col gap-2.5">
          {request.items.map(item => (
            <ItemRow key={item.id} item={item} />
          ))}
        </div>
      </SidePanelSection>

      {resolved && (
        <SidePanelSection title="Resolution">
          <Row label="Status">
            <StatusBadge status={request.status} />
          </Row>
          {request.resolvedAt && (
            <Row label="Resolved">
              {dateTime(request.resolvedAt)}
              {resolver && ` by ${resolver}`}
            </Row>
          )}
          {request.status === FeatureRequestStatus.ACCEPTED && (
            <Row label="Overrides granted">
              {request.items.filter(i => i.entitlementId).length || 'None'}
            </Row>
          )}
          {request.resolutionNote && (
            <div className="flex flex-col gap-1 text-[13px]">
              <span className="text-muted-foreground">Internal note</span>
              <p className="whitespace-pre-wrap">{request.resolutionNote}</p>
            </div>
          )}
          <div className="flex flex-col gap-1 text-[13px]">
            <span className="text-muted-foreground">
              {request.customerMessage
                ? `Emailed to the customer${request.customerNotifiedAt ? ` on ${day(request.customerNotifiedAt)}` : ''}`
                : 'The customer was not emailed.'}
            </span>
            {request.customerMessage && (
              <p className="whitespace-pre-wrap">{request.customerMessage}</p>
            )}
          </div>
        </SidePanelSection>
      )}
    </>
  )
}

const ItemRow = ({ item }: { item: FeatureRequestItem }) => (
  <div className="flex items-start justify-between gap-3 text-[13px]">
    <div className="flex min-w-0 flex-col">
      <span className="font-medium">{itemName(item)}</span>
      <span className="font-mono text-xs text-muted-foreground">{item.code}</span>
    </div>
    <div className="flex shrink-0 flex-col items-end">
      <span>{itemAsk(item) || 'Access'}</span>
      {item.entitlementId && (
        <span className="font-mono text-xs text-muted-foreground" title="Override granted">
          {item.entitlementId}
        </span>
      )}
    </div>
  </div>
)

const ResolveForm = ({
  request,
  mode,
  onBack,
  onDone,
}: {
  request: FeatureRequest
  mode: 'accept' | 'decline'
  onBack: () => void
  onDone: () => void
}) => {
  const invalidate = useInvalidateFeatureRequests()
  const features = request.items.filter(isFeature)
  const others = request.items.filter(i => !isFeature(i))
  const [grants, setGrants] = useState<GrantDraft[]>(() => grantDrafts(request.items))
  const [note, setNote] = useState('')
  const [notify, setNotify] = useState(false)
  const [message, setMessage] = useState('')
  const [messageMissing, setMessageMissing] = useState(false)
  const accepting = mode === 'accept'

  const resolve = useMutation(resolveFeatureRequest, {
    onSuccess: () => {
      void invalidate()
      toast.success(accepting ? 'Request accepted' : 'Request declined')
      onDone()
    },
    onError: error => toast.error(error.rawMessage || 'Could not resolve the request'),
  })

  const setGrant = (index: number, patch: Partial<GrantDraft>) =>
    setGrants(current => current.map((g, i) => (i === index ? { ...g, ...patch } : g)))

  const submit = () => {
    if (notify && !message.trim()) {
      setMessageMissing(true)
      return
    }
    resolve.mutate(
      resolveRequest(
        request.id,
        accepting ? { kind: 'accept', grants, requested: features } : { kind: 'decline' },
        note,
        { on: notify, message }
      )
    )
  }

  return (
    <form
      className="flex min-h-0 w-full flex-1 flex-col"
      onSubmit={event => {
        event.preventDefault()
        submit()
      }}
    >
      <SidePanelHeader
        title={accepting ? 'Accept request' : 'Decline request'}
        description={request.customerName}
        onBack={onBack}
      />
      <SidePanelBody>
        {accepting && features.length > 0 && (
          <SidePanelSection title="Overrides">
            <p className="-mt-2 text-xs text-muted-foreground">
              Each item granted adds an override for this customer. Accepting with none is fine,
              e.g. when an upsell answers the request.
            </p>
            {features.map((item, index) => (
              <GrantFields
                key={item.id}
                item={item}
                draft={grants[index]}
                onChange={patch => setGrant(index, patch)}
              />
            ))}
          </SidePanelSection>
        )}
        {accepting && others.length > 0 && (
          <SidePanelSection title={features.length > 0 ? 'Also requested' : 'Requested'}>
            <p className="-mt-2 text-xs text-muted-foreground">
              Accepting changes nothing for these: handle them yourself, e.g. change their
              subscription.
            </p>
            {others.map(item => (
              <div
                key={item.id}
                className="flex items-start justify-between gap-3 rounded-md border-[0.5px] border-foreground/[0.1] p-3 text-[13px]"
              >
                <span className="min-w-0 truncate font-medium">{itemName(item)}</span>
                <span className="shrink-0 text-xs text-muted-foreground">{itemAsk(item)}</span>
              </div>
            ))}
          </SidePanelSection>
        )}
        <SidePanelSection>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="fr-note">Internal note (optional)</Label>
            <Textarea
              id="fr-note"
              value={note}
              onChange={e => setNote(e.target.value)}
              placeholder="Never shown to the customer"
              className="min-h-16"
            />
          </div>
          <div className="flex items-start gap-3">
            <Switch id="fr-notify" checked={notify} onCheckedChange={setNotify} />
            <div className="flex flex-col gap-0.5">
              <Label htmlFor="fr-notify">Email the customer</Label>
              <span className="text-xs text-muted-foreground">
                Sends your message to the customer&apos;s billing email.
              </span>
            </div>
          </div>
          {notify && (
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="fr-message">Message to the customer</Label>
              <Textarea
                id="fr-message"
                value={message}
                onChange={e => {
                  setMessage(e.target.value)
                  setMessageMissing(false)
                }}
                className="min-h-24"
                aria-invalid={messageMissing}
              />
              {messageMissing && (
                <span className="text-xs text-destructive">Write the message to send</span>
              )}
            </div>
          )}
        </SidePanelSection>
      </SidePanelBody>
      <SidePanelFooter>
        <SidePanelCancel />
        <Button
          type="submit"
          variant="primary"
          size="sm"
          data-panel-primary
          disabled={resolve.isPending}
        >
          {accepting ? 'Accept' : 'Decline'}
        </Button>
      </SidePanelFooter>
    </form>
  )
}

const GrantFields = ({
  item,
  draft,
  onChange,
}: {
  item: FeatureRequestItem
  draft: GrantDraft
  onChange: (patch: Partial<GrantDraft>) => void
}) => {
  const checkboxId = `fr-grant-${item.id}`
  return (
    <div className="flex flex-col gap-3 rounded-md border-[0.5px] border-foreground/[0.1] p-3">
      <div className="flex items-start justify-between gap-3">
        <div className="flex min-w-0 flex-col">
          <span className="text-[13px] font-medium">{itemName(item)}</span>
          <span className="text-xs text-muted-foreground">{itemAsk(item) || 'Access'}</span>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <Checkbox
            id={checkboxId}
            checked={draft.grant}
            onCheckedChange={checked => onChange({ grant: checked === true })}
          />
          <Label htmlFor={checkboxId} className="text-xs font-normal">
            Grant override
          </Label>
        </div>
      </div>
      {draft.grant && (
        <div className="grid grid-cols-2 gap-3">
          {item.requestedValue !== undefined && (
            <div className="flex flex-col gap-1.5">
              <Label htmlFor={`fr-value-${item.id}`} className="text-xs">
                Value
              </Label>
              <Input
                id={`fr-value-${item.id}`}
                value={draft.value}
                onChange={e => onChange({ value: e.target.value })}
                placeholder={item.requestedValue}
              />
            </div>
          )}
          <div className="flex flex-col gap-1.5">
            <Label className="text-xs">Valid until</Label>
            <DatePicker
              mode="single"
              captionLayout="dropdown"
              className="w-full"
              placeholder="Never"
              date={draft.validUntil}
              onSelect={date => onChange({ validUntil: date })}
              clearable
            />
          </div>
        </div>
      )}
    </div>
  )
}
