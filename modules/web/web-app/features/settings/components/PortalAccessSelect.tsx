import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue, cn } from '@md/ui'

import { PortalAccess } from '@/rpc/api/selfserve/v1/policy_pb'

import type { AccountActions } from '@/rpc/api/selfserve/v1/policy_pb'

export const ACCESS_LABELS: Record<PortalAccess, string> = {
  [PortalAccess.UNSPECIFIED]: 'Allowed',
  [PortalAccess.ALLOWED]: 'Allowed',
  [PortalAccess.ASK_TEAM]: 'Ask your team',
  [PortalAccess.HIDDEN]: 'Hidden',
}

export const ALL_ACCESS = [PortalAccess.ALLOWED, PortalAccess.ASK_TEAM, PortalAccess.HIDDEN]
/** Credit actions: no team to ask, the customer has it or not. */
export const ON_OFF_ACCESS = [PortalAccess.ALLOWED, PortalAccess.HIDDEN]

export type AccountKey = Exclude<keyof AccountActions, '$typeName' | '$unknown'>

export const ACCOUNT_ACTIONS: {
  key: AccountKey
  label: string
  group: 'Payment & billing' | 'Credit'
  choices: PortalAccess[]
}[] = [
  {
    key: 'managePaymentMethods',
    label: 'Manage payment methods',
    group: 'Payment & billing',
    choices: ALL_ACCESS,
  },
  {
    key: 'editBillingDetails',
    label: 'Edit billing details',
    group: 'Payment & billing',
    choices: ALL_ACCESS,
  },
  { key: 'topUp', label: 'Top up credit', group: 'Credit', choices: ON_OFF_ACCESS },
  { key: 'autoTopUp', label: 'Automatic top-up', group: 'Credit', choices: ON_OFF_ACCESS },
  { key: 'spendLimits', label: 'Spend limits', group: 'Credit', choices: ON_OFF_ACCESS },
]

/**
 * The access of one portal action. `inherit` names what an unset one follows, e.g.
 * "Policy (Ask your team)"; `changed` marks a value set over it.
 */
export const PortalAccessSelect = ({
  value,
  onChange,
  choices = ALL_ACCESS,
  inherit,
  changed,
  onlyAllowed,
  disabled,
  label,
  className,
}: {
  value: PortalAccess | undefined
  onChange: (value: PortalAccess | undefined) => void
  choices?: PortalAccess[]
  inherit?: string
  changed?: boolean
  /** Restricting it needs a closed gate: only Allowed can be picked. */
  onlyAllowed?: boolean
  disabled?: boolean
  label: string
  className?: string
}) => {
  // UNSPECIFIED is 0: an unset value is falsy.
  const current = value
    ? value
    : inherit
        ? PortalAccess.UNSPECIFIED
        : PortalAccess.ALLOWED
  // A stored access the choices leave out still reads as it is.
  const shown =
    current === PortalAccess.UNSPECIFIED || choices.includes(current)
      ? choices
      : [...choices, current]
  return (
    <Select
      value={String(current)}
      onValueChange={v => {
        const access = Number(v) as PortalAccess
        onChange(access === PortalAccess.UNSPECIFIED ? undefined : access)
      }}
      disabled={disabled}
    >
      <SelectTrigger
        aria-label={label}
        className={cn(
          'h-8 w-44 text-[13px]',
          inherit && 'w-56',
          current === PortalAccess.UNSPECIFIED && 'text-muted-foreground',
          changed && 'border-brand ring-1 ring-brand',
          className
        )}
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {inherit && <SelectItem value={String(PortalAccess.UNSPECIFIED)}>{inherit}</SelectItem>}
        {shown.map(access => (
          <SelectItem
            key={access}
            value={String(access)}
            disabled={onlyAllowed && access !== PortalAccess.ALLOWED && access !== current}
          >
            {ACCESS_LABELS[access]}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}
