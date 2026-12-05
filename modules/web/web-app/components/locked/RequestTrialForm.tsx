import { ConnectError } from '@connectrpc/connect'
import {
  Button,
  Checkbox,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
  Label,
  Textarea,
} from '@md/ui'
import { useMutation } from '@tanstack/react-query'
import { CheckCircle2 } from 'lucide-react'
import { ReactNode, useState } from 'react'

import { slotItems } from '@/edition'
import { useFeaturesQuery } from '@/hooks/useEntitlement'

import { DEFAULT_TRIAL_DAYS, trialFeatures } from './trialRequest'

import type { OwnFeatureRequest } from '@/edition/types'
import type { FeatureProduct } from '@/rpc/api/features/v1/features_pb'

/**
 * Where a trial request goes here: Cloud, or the instance's license issuer. `send` is unset when
 * neither is (no license, or the open-source edition); `loading` while that is not known yet.
 */
export const useRequestChannel = () => {
  const states = slotItems('locked.requestChannel').map(channel => ({
    available: channel.useAvailable(),
    send: channel.useSend(),
  }))
  const found = states.find(state => state.available)
  return {
    send: found?.send,
    loading: !found && states.some(state => state.available === undefined),
  }
}

type Target = {
  product?: FeatureProduct
  /** Feature codes asked for when no product names them. */
  features?: string[]
}

/** The request itself: the features of the product, the trial's length and a message. */
const RequestTrialFields = ({
  product,
  features: codes,
  send,
  footer,
  onDone,
}: Target & {
  send: (request: OwnFeatureRequest) => Promise<unknown>
  footer: (submit: ReactNode) => ReactNode
  onDone?: () => void
}) => {
  const entitlements = useFeaturesQuery().data?.entitlements
  const offered = product
    ? trialFeatures(entitlements, product.code).map(e => ({ code: e.code, name: e.name ?? e.code }))
    : (codes ?? []).map(code => ({
        code,
        name: entitlements?.find(e => e.code === code)?.name ?? code,
      }))
  const [unchecked, setUnchecked] = useState<Set<string>>(new Set())
  const [days, setDays] = useState(String(DEFAULT_TRIAL_DAYS))
  const [message, setMessage] = useState('')
  const picked = offered.filter(f => !unchecked.has(f.code))
  const trialDays = Number(days)
  const daysValid = Number.isInteger(trialDays) && trialDays > 0

  const request = useMutation({
    mutationFn: () =>
      send({
        features: picked.map(f => ({ code: f.code, trialDays })),
        message: message.trim(),
      }),
  })

  if (request.isSuccess) {
    return (
      <div className="flex flex-col gap-4">
        <div className="flex items-start gap-3 text-sm">
          <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-success" />
          <span>Request sent. We will get back to you by email.</span>
        </div>
        {onDone && (
          <div className="flex justify-end">
            <Button variant="primary" size="sm" onClick={onDone}>
              Done
            </Button>
          </div>
        )}
      </div>
    )
  }

  const toggle = (code: string, on: boolean) =>
    setUnchecked(current => {
      const next = new Set(current)
      if (on) next.delete(code)
      else next.add(code)
      return next
    })

  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={event => {
        event.preventDefault()
        request.mutate()
      }}
    >
      {offered.length > 1 && (
        <div className="flex flex-col gap-2">
          <Label>Features</Label>
          {offered.map(f => (
            <div key={f.code} className="flex items-center gap-2">
              <Checkbox
                id={`trial-${f.code}`}
                checked={!unchecked.has(f.code)}
                onCheckedChange={checked => toggle(f.code, checked === true)}
              />
              <Label htmlFor={`trial-${f.code}`} className="font-normal">
                {f.name}
              </Label>
            </div>
          ))}
        </div>
      )}
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="trial-days">Trial length (days)</Label>
        <Input
          id="trial-days"
          inputMode="numeric"
          className="w-28"
          value={days}
          onChange={e => setDays(e.target.value)}
          aria-invalid={!daysValid}
        />
      </div>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="trial-message">Message (optional)</Label>
        <Textarea
          id="trial-message"
          value={message}
          onChange={e => setMessage(e.target.value)}
          placeholder="What you would like to try it for"
          className="min-h-20"
          maxLength={2000}
        />
      </div>
      {request.error && (
        <span className="text-xs text-destructive">
          {ConnectError.from(request.error).rawMessage || 'The request could not be sent.'}
        </span>
      )}
      {footer(
        <Button
          type="submit"
          variant="primary"
          size="sm"
          disabled={picked.length === 0 || !daysValid || request.isPending}
        >
          Send request
        </Button>
      )}
    </form>
  )
}

/** "Request a trial" as a dialog over the page it was clicked on. */
export const RequestTrialDialog = ({
  send,
  onClose,
  ...target
}: Target & {
  send: (request: OwnFeatureRequest) => Promise<unknown>
  onClose: () => void
}) => (
  <Dialog open onOpenChange={open => !open && onClose()}>
    <DialogContent className="max-w-md">
      <DialogHeader>
        <DialogTitle>
          {target.product ? `Request a trial of ${target.product.name}` : 'Request a trial'}
        </DialogTitle>
        <DialogDescription>We review each request and reply by email.</DialogDescription>
      </DialogHeader>
      <RequestTrialFields
        {...target}
        send={send}
        onDone={onClose}
        footer={submit => (
          <DialogFooter>
            <Button type="button" variant="ghost" size="sm" onClick={onClose}>
              Cancel
            </Button>
            {submit}
          </DialogFooter>
        )}
      />
    </DialogContent>
  </Dialog>
)

/** The same request inline, e.g. on the help page. */
export const RequestTrialInline = ({
  send,
  ...target
}: Target & { send: (request: OwnFeatureRequest) => Promise<unknown> }) => (
  <RequestTrialFields
    {...target}
    send={send}
    footer={submit => <div className="flex justify-end">{submit}</div>}
  />
)
