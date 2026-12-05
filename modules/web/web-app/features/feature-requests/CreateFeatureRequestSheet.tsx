import {
  Button,
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  Input,
  Label,
  Popover,
  PopoverContent,
  PopoverTrigger,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
  Tabs,
  TabsList,
  TabsTrigger,
  Textarea,
} from '@md/ui'
import { PlusIcon, XIcon } from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'

import { isOnOff } from '@/features/entitlements/model'
import { productSections } from '@/features/entitlements/productGroups'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useMutation, useQuery } from '@/lib/connectrpc'
import { listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { listFeatures } from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'
import { FeatureOrder } from '@/rpc/api/entitlements/v1/entitlements_pb'
import { FeatureStatus } from '@/rpc/api/entitlements/v1/models_pb'
import { createFeatureRequest } from '@/rpc/api/featurerequests/v1/featurerequests-FeatureRequestsService_connectquery'
import { RequestTargetKind } from '@/rpc/api/featurerequests/v1/models_pb'
import { PlanStatus } from '@/rpc/api/plans/v1/models_pb'
import { listPlans } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { searchProducts } from '@/rpc/api/products/v1/products-ProductsService_connectquery'

import { KIND_LABEL } from './model'
import { useInvalidateFeatureRequests } from './useInvalidateFeatureRequests'

import type { Feature } from '@/rpc/api/entitlements/v1/models_pb'

/** Something to ask for: the feature is set for a feature only. */
type Choice = { kind: RequestTargetKind; id: string; name: string; feature?: Feature }
type ItemDraft = Choice & { value: string; trialDays: string }

const KINDS = [
  { kind: RequestTargetKind.FEATURE, label: 'Feature' },
  { kind: RequestTargetKind.PLAN, label: 'Plan' },
  { kind: RequestTargetKind.ADD_ON, label: 'Add-on' },
  { kind: RequestTargetKind.PRODUCT, label: 'Product' },
]

const draftKey = (choice: Pick<Choice, 'kind' | 'id'>) => `${choice.kind}:${choice.id}`

/** Records a request on the customer's behalf, e.g. one made on a call. */
export const CreateFeatureRequestSheet = ({
  customerId,
  onClose,
}: {
  customerId: string
  onClose: () => void
}) => {
  const invalidate = useInvalidateFeatureRequests()
  const [items, setItems] = useState<ItemDraft[]>([])
  const [message, setMessage] = useState('')
  const [requestedBy, setRequestedBy] = useState('')
  const [submitted, setSubmitted] = useState(false)

  const create = useMutation(createFeatureRequest, {
    onSuccess: () => {
      void invalidate()
      toast.success('Request recorded')
      onClose()
    },
    onError: error => toast.error(error.rawMessage || 'Could not record the request'),
  })

  const trialIssue = (draft: ItemDraft) => {
    const raw = draft.trialDays.trim()
    return raw && !(Number.isInteger(Number(raw)) && Number(raw) > 0)
      ? 'A whole number of days'
      : undefined
  }
  const invalid = items.length === 0 || items.some(trialIssue)

  const update = (index: number, patch: Partial<ItemDraft>) =>
    setItems(current => current.map((d, i) => (i === index ? { ...d, ...patch } : d)))

  const submit = () => {
    setSubmitted(true)
    if (invalid) return
    create.mutate({
      customerId,
      message: message.trim(),
      requestedBy: requestedBy.trim() || undefined,
      items: items.map(d => ({
        target: { kind: d.kind, id: d.id },
        requestedValue: (d.feature && d.value.trim()) || undefined,
        trialDays: d.trialDays.trim() ? Number(d.trialDays) : undefined,
      })),
    })
  }

  return (
    <SidePanel
      open
      onOpenChange={next => !next && onClose()}
      size="md"
      dirty={items.length > 0 || !!message}
    >
      <form
        className="flex min-h-0 w-full flex-1 flex-col"
        onSubmit={event => {
          event.preventDefault()
          submit()
        }}
      >
        <SidePanelHeader title="New request" />
        <SidePanelBody>
          <SidePanelSection
            title="Requested"
            actions={
              <ItemAdder
                exclude={new Set(items.map(draftKey))}
                onAdd={choice =>
                  setItems(current => [...current, { ...choice, value: '', trialDays: '' }])
                }
              />
            }
          >
            {items.length === 0 ? (
              <span
                className={submitted ? 'text-xs text-destructive' : 'text-xs text-muted-foreground'}
              >
                Add what the customer asked for: features, a plan, an add-on or a product.
              </span>
            ) : (
              items.map((draft, index) => (
                <div
                  key={draftKey(draft)}
                  className="flex flex-col gap-3 rounded-md border-[0.5px] border-foreground/[0.1] p-3"
                >
                  <div className="flex items-start justify-between gap-3">
                    <div className="flex min-w-0 flex-col">
                      <span className="text-[13px] font-medium">{draft.name}</span>
                      {draft.feature ? (
                        <span className="font-mono text-xs text-muted-foreground">
                          {draft.feature.code}
                        </span>
                      ) : (
                        <span className="text-xs text-muted-foreground">
                          {KIND_LABEL[draft.kind]}
                        </span>
                      )}
                    </div>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="size-7"
                      aria-label={`Remove ${draft.name}`}
                      onClick={() => setItems(current => current.filter((_, i) => i !== index))}
                    >
                      <XIcon size={14} />
                    </Button>
                  </div>
                  <div className="grid grid-cols-2 gap-3">
                    {draft.feature && !isOnOff(draft.feature) && (
                      <div className="flex flex-col gap-1.5">
                        <Label htmlFor={`fr-new-value-${index}`} className="text-xs">
                          Value (optional)
                        </Label>
                        <Input
                          id={`fr-new-value-${index}`}
                          value={draft.value}
                          placeholder="e.g. 500 or unlimited"
                          onChange={e => update(index, { value: e.target.value })}
                        />
                      </div>
                    )}
                    <div className="flex flex-col gap-1.5">
                      <Label htmlFor={`fr-new-trial-${index}`} className="text-xs">
                        Trial days (optional)
                      </Label>
                      <Input
                        id={`fr-new-trial-${index}`}
                        inputMode="numeric"
                        value={draft.trialDays}
                        onChange={e => update(index, { trialDays: e.target.value })}
                        aria-invalid={!!trialIssue(draft)}
                      />
                      {trialIssue(draft) && (
                        <span className="text-xs text-destructive">{trialIssue(draft)}</span>
                      )}
                    </div>
                  </div>
                </div>
              ))
            )}
          </SidePanelSection>
          <SidePanelSection className="flex flex-col gap-4">
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="fr-new-requested-by">Requested by</Label>
              <Input
                id="fr-new-requested-by"
                value={requestedBy}
                onChange={e => setRequestedBy(e.target.value)}
                placeholder="Who asked, e.g. jane@acme.com"
              />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="fr-new-message">Message</Label>
              <Textarea
                id="fr-new-message"
                value={message}
                onChange={e => setMessage(e.target.value)}
                placeholder="What the customer asked, in their words"
                className="min-h-24"
              />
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
            disabled={create.isPending}
          >
            Record request
          </Button>
        </SidePanelFooter>
      </form>
    </SidePanel>
  )
}

const ItemAdder = ({
  exclude,
  onAdd,
}: {
  exclude: ReadonlySet<string>
  onAdd: (choice: Choice) => void
}) => {
  const [open, setOpen] = useState(false)
  const [kind, setKind] = useState<RequestTargetKind>(RequestTargetKind.FEATURE)
  const [search, setSearch] = useState('')
  const debounced = useDebounceValue(search, 300) || undefined
  const choices = useChoices(open ? kind : undefined, debounced)
  const groups = choices.groups.map(group => ({
    ...group,
    items: group.items.filter(choice => !exclude.has(draftKey(choice))),
  }))
  const kindLabel = KINDS.find(k => k.kind === kind)?.label.toLowerCase()

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button type="button" variant="ghost" size="sm" className="h-7 gap-1 px-2 text-xs">
          <PlusIcon size={13} /> Add
        </Button>
      </PopoverTrigger>
      <PopoverContent className="w-80 p-0" align="end">
        <Tabs
          value={String(kind)}
          onValueChange={value => {
            setKind(Number(value))
            setSearch('')
          }}
          className="p-2 pb-0"
        >
          <TabsList variant="field" className="flex w-full">
            {KINDS.map(k => (
              <TabsTrigger key={k.kind} value={String(k.kind)} className="flex-1 text-xs">
                {k.label}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        <Command shouldFilter={false}>
          <CommandInput
            placeholder={`Search ${kindLabel}s`}
            value={search}
            onValueChange={setSearch}
          />
          <CommandList>
            <CommandEmpty>{choices.loading ? 'Loading…' : `No ${kindLabel} found.`}</CommandEmpty>
            {groups.map((group, index) => (
              <CommandGroup key={group.name ?? index} heading={group.name}>
                {group.items.map(choice => (
                  <CommandItem
                    key={choice.id}
                    value={choice.id}
                    onSelect={() => {
                      onAdd(choice)
                      setOpen(false)
                      setSearch('')
                    }}
                  >
                    <span className="flex min-w-0 items-baseline gap-2">
                      <span className="truncate">{choice.name}</span>
                      {choice.feature && (
                        <span className="truncate font-mono text-xs text-muted-foreground">
                          {choice.feature.code}
                        </span>
                      )}
                    </span>
                  </CommandItem>
                ))}
              </CommandGroup>
            ))}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  )
}

type ChoiceGroup = { name?: string; items: Choice[] }

/** What the picker lists for `kind`, fetched only while it shows that kind. */
const useChoices = (
  kind: RequestTargetKind | undefined,
  search: string | undefined
): { loading: boolean; groups: ChoiceGroup[] } => {
  const pagination = { page: 0, perPage: 100 }
  const features = useQuery(
    listFeatures,
    {
      pagination,
      statuses: [FeatureStatus.ACTIVE, FeatureStatus.DISABLED],
      search,
      order: FeatureOrder.PRODUCT,
    },
    { enabled: kind === RequestTargetKind.FEATURE }
  )
  const plans = useQuery(
    listPlans,
    { filters: { search, statuses: [PlanStatus.ACTIVE], types: [] }, pagination },
    { enabled: kind === RequestTargetKind.PLAN }
  )
  const addOns = useQuery(
    listAddOns,
    { search, pagination },
    { enabled: kind === RequestTargetKind.ADD_ON }
  )
  const products = useQuery(
    searchProducts,
    { query: search, pagination },
    { enabled: kind === RequestTargetKind.PRODUCT }
  )

  const flat = (loading: boolean, items: Choice[]) => ({ loading, groups: [{ items }] })
  switch (kind) {
    case RequestTargetKind.FEATURE: {
      const items = (features.data?.features ?? []).map(feature => ({
        kind,
        id: feature.id,
        name: feature.name,
        feature,
      }))
      return {
        loading: features.isLoading,
        groups: productSections(items, c => c.feature?.product) ?? [{ items }],
      }
    }
    case RequestTargetKind.PLAN:
      return flat(
        plans.isLoading,
        (plans.data?.plans ?? []).map(p => ({ kind, id: p.id, name: p.name }))
      )
    case RequestTargetKind.ADD_ON:
      return flat(
        addOns.isLoading,
        (addOns.data?.addOns ?? [])
          .filter(a => !a.archivedAt)
          .map(a => ({ kind, id: a.id, name: a.name }))
      )
    case RequestTargetKind.PRODUCT:
      return flat(
        products.isLoading,
        (products.data?.products ?? []).map(p => ({ kind, id: p.id, name: p.name }))
      )
    default:
      return flat(false, [])
  }
}
