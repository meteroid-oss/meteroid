import { ConnectError } from '@connectrpc/connect'
import { createConnectQueryKey, skipToken, useMutation } from '@connectrpc/connect-query'
import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Skeleton,
  cn,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { PlusIcon, XIcon } from 'lucide-react'
import { useMemo, useState } from 'react'
import { toast } from 'sonner'

import { SortableList } from '@/components/SortableList'
import { Grip } from '@/features/plans/storefront/OfferedPlans'
import { ISLAND, SettingRow, SettingRows } from '@/features/plans/storefront/parts'
import { type SwitchChoice, switchChoices } from '@/features/plans/storefront/switchChoices'
import { useQuery } from '@/lib/connectrpc'
import { PlanOverview } from '@/rpc/api/plans/v1/models_pb'
import {
  getPricingPage,
  getPricingPageSwitches,
  updatePricingPageSwitches,
} from '@/rpc/api/pricingpage/v1/pricingpage-PricingPageService_connectquery'

/** Option aliases and currency codes in order; undefined: automatic. */
interface Switches {
  options?: string[]
  currencies?: string[]
}

/**
 * What the pricing page lets a visitor switch between: options and currencies, each automatic
 * (what the plans on offer sell) or chosen and ordered, the first shown first. Saved on change.
 */
export const PageSwitches = ({
  familyId,
  plans,
  canEdit,
}: {
  familyId: string
  /** Every plan of the product line. */
  plans: PlanOverview[]
  canEdit: boolean
}) => {
  const queryClient = useQueryClient()
  const saved = useQuery(
    getPricingPageSwitches,
    familyId ? { productFamilyId: familyId } : skipToken
  ).data?.switches
  // The page as a visitor first sees it: what the automatic switches offer.
  const page = useQuery(getPricingPage, familyId ? { productFamilyId: familyId } : skipToken).data
    ?.page
  const update = useMutation(updatePricingPageSwitches)
  const [pending, setPending] = useState<Switches>()
  const choices = useMemo(() => switchChoices(plans), [plans])

  if (!saved || !page) return <Skeleton className="h-28 w-full rounded-lg" />

  const shown: Switches = pending ?? {
    options: saved.options?.values,
    currencies: saved.currencies?.values,
  }

  const save = async (next: Switches) => {
    setPending(next)
    try {
      await update.mutateAsync({
        switches: {
          productFamilyId: familyId,
          options: next.options ? { values: next.options } : undefined,
          currencies: next.currencies ? { values: next.currencies } : undefined,
        },
      })
      // The page and its switches read the same service.
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getPricingPage.parent,
          cardinality: undefined,
        }),
      })
    } catch (error) {
      toast.error(
        (error instanceof ConnectError && error.rawMessage) || 'The switches could not be saved'
      )
    } finally {
      setPending(undefined)
    }
  }

  const optionNames = page.options.map(option => option.name)
  return (
    <SettingRows>
      <SwitchSetting
        title="Options"
        automatic={page.options.map(option => option.alias)}
        automaticLabel={optionNames.length > 1 ? optionNames.join(' · ') : undefined}
        chosen={shown.options}
        choices={choices.options}
        showValue
        canEdit={canEdit}
        onChange={options => save({ ...shown, options })}
      />
      <SwitchSetting
        title="Currencies"
        automatic={page.currencies}
        automaticLabel={page.currencies.length > 1 ? page.currencies.join(' · ') : undefined}
        chosen={shown.currencies}
        onPage={pending ? undefined : page.currencies}
        choices={choices.currencies}
        canEdit={canEdit}
        onChange={currencies => save({ ...shown, currencies })}
      />
    </SettingRows>
  )
}

const SwitchSetting = ({
  title,
  automatic,
  automaticLabel,
  chosen,
  choices,
  showValue,
  onPage,
  canEdit,
  onChange,
}: {
  title: string
  /** The values the automatic switch offers now. */
  automatic: string[]
  /** Undefined: no switch, one value only. */
  automaticLabel?: string
  chosen?: string[]
  choices: SwitchChoice[]
  /** Show each value beside its label (an option's alias). */
  showValue?: boolean
  /** The values the page offers now: a chosen one sold but missing sells no option on the page. */
  onPage?: string[]
  canEdit: boolean
  onChange: (values: string[] | undefined) => void
}) => {
  const choiceOf = (value: string) => choices.find(choice => choice.value === value)
  const addable = choices.filter(choice => !chosen?.includes(choice.value))
  // Custom starts from what the page offers now.
  const start = () => {
    const now = automatic.filter(value => choiceOf(value))
    return now.length > 0 ? now : choices.slice(0, 1).map(choice => choice.value)
  }

  return (
    <SettingRow
      title={title}
      detail={chosen ? undefined : (automaticLabel ?? 'No switch')}
      wide
      control={
        <Select
          value={chosen ? 'custom' : 'automatic'}
          onValueChange={mode => onChange(mode === 'custom' ? start() : undefined)}
          disabled={!canEdit || (!chosen && choices.length === 0)}
        >
          <SelectTrigger aria-label={`${title} on the page`} className="h-8 text-xs">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="automatic">Automatic</SelectItem>
            <SelectItem value="custom">Custom</SelectItem>
          </SelectContent>
        </Select>
      }
    >
      {chosen && (
        <div className={cn(ISLAND, 'mt-3')}>
          <SortableList
            items={chosen}
            getKey={value => value}
            getLabel={value => choiceOf(value)?.label ?? value}
            disabled={!canEdit}
            onReorder={onChange}
            className="[&>li+li]:border-t-[0.5px] [&>li+li]:border-foreground/[0.08]"
            renderItem={value => {
              const choice = choiceOf(value)
              return (
                <div className="group/row flex min-h-10 items-center gap-3 py-1.5 pl-3.5 pr-2">
                  {canEdit && <Grip />}
                  <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1">
                    <span className="truncate font-medium">{choice?.label ?? value}</span>
                    {showValue && (
                      <span className="font-mono text-xs text-muted-foreground">{value}</span>
                    )}
                    {chosen[0] === value && (
                      <Badge size="sm" variant="secondary">
                        Default
                      </Badge>
                    )}
                    {!choice ? (
                      <Badge size="sm" variant="warning">
                        Not sold
                      </Badge>
                    ) : (
                      onPage &&
                      !onPage.includes(value) && (
                        <Badge size="sm" variant="warning">
                          Not shown
                        </Badge>
                      )
                    )}
                  </span>
                  {choice && (
                    <span className="truncate text-xs text-muted-foreground">
                      {choice.plans.join(' · ')}
                    </span>
                  )}
                  {canEdit && (
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Remove ${choice?.label ?? value}`}
                      disabled={chosen.length === 1}
                      onClick={() => onChange(chosen.filter(other => other !== value))}
                      className="size-7 shrink-0 rounded-full text-muted-foreground hover:text-foreground"
                    >
                      <XIcon size={14} />
                    </Button>
                  )}
                </div>
              )
            }}
          />
          {canEdit && addable.length > 0 && (
            <div className="border-t-[0.5px] border-foreground/[0.08] px-2 py-1">
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button variant="ghost" size="sm" className="h-7 gap-1.5 text-muted-foreground">
                    <PlusIcon size={13} />
                    Add
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="start">
                  {addable.map(choice => (
                    <DropdownMenuItem
                      key={choice.value}
                      onSelect={() => onChange([...chosen, choice.value])}
                    >
                      {choice.label}
                      {showValue && (
                        <span className="ml-2 font-mono text-xs text-muted-foreground">
                          {choice.value}
                        </span>
                      )}
                    </DropdownMenuItem>
                  ))}
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          )}
        </div>
      )}
    </SettingRow>
  )
}
