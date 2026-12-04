import { Badge } from '@md/ui'
import { keepPreviousData } from '@tanstack/react-query'
import SelectChevrons from '@ui/assets/select-chevrons.svg?react'
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@ui/components'
import { cn } from '@ui/lib'
import { Check, Plus } from 'lucide-react'
import { useState } from 'react'

import { useResourceTypes } from '@/features/resources/hooks'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useQuery } from '@/lib/connectrpc'
import { PlanStatus, PlanVersion } from '@/rpc/api/plans/v1/models_pb'
import {
  getPlanWithVersionByVersionId,
  listPlans,
} from '@/rpc/api/plans/v1/plans-PlansService_connectquery'

interface Props {
  value?: PlanVersion['id']
  onChange: (id: PlanVersion['id']) => void
  /** Classes for the trigger, e.g. to fill its field instead of the standalone 180px. */
  triggerClassName?: string
  placeholder?: string
  /** Where a new plan is made: offered last in the list, apart. It opens in a new tab, as a
   *  new plan is a draft until published, and the form here keeps its state meanwhile. */
  createPlanHref?: string
}

const CREATE_PLAN = '__create_plan__'

/**
 * Picks an active plan's current version, searching the plans as you type: a tenant can have more
 * plans than one page of the list holds.
 */
export const SubscribablePlanVersionSelect = ({
  value,
  onChange,
  triggerClassName,
  placeholder = 'Choose one',
  createPlanHref,
}: Props) => {
  const [open, setOpen] = useState(false)
  const [search, setSearch] = useState('')

  const chosenQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: value ?? '' },
    { enabled: Boolean(value) }
  )
  const chosen = value ? chosenQuery.data?.plan?.plan?.name : undefined

  const choose = (next: string) => {
    if (next === CREATE_PLAN) {
      if (createPlanHref) window.open(createPlanHref, '_blank', 'noopener')
    } else {
      onChange(next)
    }
    setOpen(false)
    setSearch('')
  }

  return (
    <Popover
      open={open}
      onOpenChange={next => {
        setOpen(next)
        if (!next) setSearch('')
      }}
    >
      <PopoverTrigger asChild>
        <button
          type="button"
          role="combobox"
          aria-expanded={open}
          className={cn(
            'flex h-8 w-[180px] items-center justify-between gap-2.5 whitespace-nowrap rounded-md border border-field-border bg-field px-3 py-1 text-left text-[13px] font-medium text-field-foreground transition-[border-color,box-shadow] focus:outline-none focus-visible:border-foreground/25 focus-visible:ring-[3px] focus-visible:ring-foreground/8 disabled:cursor-not-allowed disabled:opacity-50',
            triggerClassName
          )}
        >
          <span className={cn('truncate', !chosen && 'text-field-placeholder')}>
            {chosen ?? placeholder}
          </span>
          <SelectChevrons aria-hidden className="shrink-0" />
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-[var(--radix-popover-trigger-width)] min-w-60 p-0">
        {/* The server searches: cmdk shows the results as they come, without filtering them. */}
        <Command shouldFilter={false}>
          <CommandInput placeholder="Search plans…" value={search} onValueChange={setSearch} />
          <CommandList>
            {open && <PlanItems search={search} value={value} onSelect={choose} />}
            {createPlanHref && (
              <>
                <CommandSeparator />
                <CommandGroup>
                  <CommandItem value={CREATE_PLAN} onSelect={choose}>
                    <Plus className="h-3.5 w-3.5" aria-hidden />
                    Create new plan
                  </CommandItem>
                </CommandGroup>
              </>
            )}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  )
}

const PlanItems = ({
  search,
  value,
  onSelect,
}: {
  search: string
  value?: string
  onSelect: (versionId: string) => void
}) => {
  const debouncedSearch = useDebounceValue(search.trim(), 150)
  const plansQuery = useQuery(
    listPlans,
    {
      filters: {
        statuses: [PlanStatus.ACTIVE],
        types: [],
        search: debouncedSearch.length > 0 ? debouncedSearch : undefined,
      },
      pagination: { perPage: 50, page: 0 },
    },
    { placeholderData: keepPreviousData }
  )
  const { byId: resourceTypes } = useResourceTypes()
  const plans = (plansQuery.data?.plans ?? []).filter(p => !!p.activeVersion?.id)

  return (
    <>
      {!plansQuery.isLoading && <CommandEmpty>No plan found.</CommandEmpty>}
      <CommandGroup>
        {plans.map(p => {
          const versionId = p.activeVersion!.id
          const soldFor = p.soldForResourceTypeId
            ? resourceTypes.get(p.soldForResourceTypeId)
            : undefined
          return (
            <CommandItem key={versionId} value={versionId} onSelect={onSelect}>
              <span className="truncate">{p.name}</span>
              {soldFor && (
                <Badge variant="secondary" size="sm">
                  per {soldFor.name}
                </Badge>
              )}
              {versionId === value && (
                <Check className="ml-auto h-3.5 w-3.5 text-menu-foreground" />
              )}
            </CommandItem>
          )
        })}
      </CommandGroup>
    </>
  )
}
