import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@md/ui'
import { keepPreviousData } from '@tanstack/react-query'
import { HelpCircleIcon } from 'lucide-react'

import { Switcher } from '@/features/plans/ladder/Switcher'
import { optionSavingLabel } from '@/features/plans/pricingpage/cardPrice'
import { useQuery } from '@/lib/connectrpc'
import { getPricingPage } from '@/rpc/api/pricingpage/v1/pricingpage-PricingPageService_connectquery'
import { PageOption } from '@/rpc/api/pricingpage/v1/pricingpage_pb'

/** The options a product line's plans are sold in, each with its saving: "Yearly · 2 months
 * free". */
export const OptionSwitch = ({
  familyId,
  currency,
  options,
  value,
  onChange,
  size,
  variant = 'switch',
}: {
  familyId: string
  currency: string
  options: PageOption[]
  value: string | undefined
  onChange: (alias: string) => void
  size?: 'sm' | 'md'
  /** `select`: a compact select, as the currency beside it (the Storefront's preview). */
  variant?: 'switch' | 'select'
}) =>
  variant === 'select' ? (
    <Select value={value ?? options[0]?.alias} onValueChange={onChange}>
      <SelectTrigger
        aria-label="Option"
        className="h-7 w-auto min-w-0 max-w-[160px] shrink-0 px-2.5 text-xs"
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent align="end">
        {options.map(option => (
          <SelectItem key={option.alias} value={option.alias}>
            <OptionLabel familyId={familyId} currency={currency} option={option} />
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  ) : (
    <Switcher
      label="Option"
      size={size}
      value={value}
      onChange={onChange}
      items={options.map(option => ({
        value: option.alias,
        label: <OptionLabel familyId={familyId} currency={currency} option={option} />,
      }))}
    />
  )

// Each option's page is read for its cards' saving; switching to it then shows at once.
const OptionLabel = ({
  familyId,
  currency,
  option,
}: {
  familyId: string
  currency: string
  option: PageOption
}) => {
  const page = useQuery(
    getPricingPage,
    { productFamilyId: familyId, currency, option: option.alias },
    { placeholderData: keepPreviousData }
  ).data?.page
  const saving = page && page.option === option.alias ? optionSavingLabel(page.cards) : undefined
  return (
    <>
      {option.name}
      {saving && (
        <>
          <span className="text-success"> · {saving}</span>
          <SavingHelp />
        </>
      )}
    </>
  )
}

const SAVING_HELP =
  "Compares each plan's fixed fees with 12 months of its monthly price; seats and usage aren't included."

// Inside the switch's button: a span, never a nested button.
const SavingHelp = () => (
  <Tooltip>
    <TooltipTrigger asChild>
      <span className="ml-1 inline-flex cursor-help align-middle text-muted-foreground">
        <HelpCircleIcon size={11} aria-label={SAVING_HELP} />
      </span>
    </TooltipTrigger>
    <TooltipContent className="max-w-56">{SAVING_HELP}</TooltipContent>
  </Tooltip>
)
