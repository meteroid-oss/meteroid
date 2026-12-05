import {
  Button,
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  Input,
  InputFormField,
  Switch,
  Tabs,
  TabsList,
  TabsTrigger,
  Textarea,
  cn,
} from '@md/ui'
import { Building2, Plus, User, UserPlus, X } from 'lucide-react'
import { useState } from 'react'
import { useFieldArray, useFormContext } from 'react-hook-form'

import { ChoiceCards } from '@/components/form/ChoiceCards'
import { IntentUpsell, useIntentGate } from '@/components/locked/IntentUpsell'
import { AddMenuButton } from '@/features/customers/cards/ContainedTableSection'
import { Island, IslandFoot, IslandLabel, SettingsRow } from '@/features/pricing/lines/Island'
import { ADD_BUTTON, CONTAINER, ISLAND_ROW, ROW_MENU } from '@/features/pricing/lines/editorStyles'
import { defaultConsentText } from '@/features/quotes/detail/signers'
import { CollapsibleItem } from '@/features/quotes/editor/CollapsibleItem'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import { PlanLockChip } from '@/features/settings/components/PlanLockChip'
import { entitlementCodes } from '@/hooks/useEntitlement'
import { useQuery } from '@/lib/connectrpc'
import { QuoteSignatureLevel } from '@/rpc/api/quotes/v1/models_pb'
import { listUsers, me } from '@/rpc/api/users/v1/users-UsersService_connectquery'

import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type {
  CountersignerState,
  CustomerActionsState,
  QuoteV2State,
} from '@/features/quotes/editor/quoteV2'
import type { GateState } from '@/hooks/useEntitlement'
import type { Dispatch, ReactNode, SetStateAction } from 'react'

const LEVEL_HELP: Record<QuoteSignatureLevel, string> = {
  [QuoteSignatureLevel.SIMPLE]:
    'The signer types or draws a signature; their IP address and browser are recorded.',
  [QuoteSignatureLevel.VERIFIED]:
    'The signer also confirms a code emailed to them, and a sealed completion certificate is issued.',
}

const CUSTOMER_ACTIONS: { key: keyof CustomerActionsState; label: string }[] = [
  { key: 'questions', label: 'Ask questions' },
  { key: 'changeRequests', label: 'Request changes' },
  { key: 'decline', label: 'Decline' },
]

interface SignersSectionProps {
  v2: QuoteV2State
  setV2: Dispatch<SetStateAction<QuoteV2State>>
  allowMultipleRecipients: GateState
  allowVerified: GateState
  allowCountersigners: GateState
  allowCustomerActions: GateState
  /** Adding or removing a recipient is no field change: the autosave is told directly. */
  onRecipientsChange: () => void
  /** The customer's recipients belong to one deal: a template has none. */
  dealFields?: boolean
  /** What happens once the quote is signed: e.g. the subscription created then. */
  afterSigning?: ReactNode
  /** Until when it can be signed: its field, among the signing's settings. */
  expiry?: ReactNode
  /** After the signing's blocks: e.g. the internal notes, what blocks sending. */
  after?: ReactNode
}

/** Who signs the quote, how, and what else the customer can do with it. */
export const SignersSection = ({
  v2,
  setV2,
  allowMultipleRecipients,
  allowVerified,
  allowCountersigners,
  allowCustomerActions,
  onRecipientsChange,
  dealFields = true,
  afterSigning,
  expiry,
  after,
}: SignersSectionProps) => {
  const { control } = useFormContext<QuoteFormValues>()
  const recipients = useFieldArray({ control, name: 'recipients' })

  const setCountersigners = (update: (list: CountersignerState[]) => CountersignerState[]) =>
    setV2(prev => ({ ...prev, countersigners: update(prev.countersigners) }))

  const updateCountersigner = (index: number, patch: Partial<CountersignerState>) =>
    setCountersigners(list => list.map((c, i) => (i === index ? { ...c, ...patch } : c)))

  const signersInUse = allowMultipleRecipients === 'open'
  const countersignersInUse = allowCountersigners === 'open'
  const signerGate = useIntentGate(entitlementCodes.CPQ, signersInUse)
  const addSigner = dealFields && signerGate !== 'hidden'
  const countersignerGate = useIntentGate(entitlementCodes.CPQ, countersignersInUse)

  // Countersigners from your team: its members, you first, those already listed left out. Their
  // name and email are copied in; nothing ties the quote to the account.
  const [addingCounter, setAddingCounter] = useState(false)
  const myId = useQuery(me).data?.user?.id
  const listed = new Set(v2.countersigners.map(c => c.email.trim().toLowerCase()))
  const team = (useQuery(listUsers).data?.users ?? [])
    .filter(u => !listed.has(u.email.toLowerCase()))
    .map(u => ({
      id: u.id,
      email: u.email,
      name: [u.firstName, u.lastName].filter(Boolean).join(' '),
      you: u.id === myId,
    }))
    .sort(
      (a, b) =>
        Number(b.you) - Number(a.you) || (a.name || a.email).localeCompare(b.name || b.email)
    )
  const addCountersigner = (person: { name: string; email: string }) => {
    setAddingCounter(false)
    setCountersigners(list => [...list, { ...person, title: '', automatic: false }])
  }

  // No number: the signers of one side sign in any order.
  const person = (_index: number, kind: string) => (
    <span className="flex size-7 shrink-0 items-center justify-center rounded-full bg-foreground/[0.06] text-muted-foreground">
      {kind === 'customer' ? <User size={14} /> : <Building2 size={14} />}
    </span>
  )

  /** A side's band at the top of its rows: who, and when they sign. */
  const groupHead = (title: string, when: string) => (
    <div className="flex h-8 items-center gap-1.5 border-t-[0.5px] border-foreground/[0.08] bg-foreground/[0.025] px-3.5 text-xs">
      <span className="font-medium text-foreground">{title}</span>
      <span className="text-muted-foreground">· {when}</span>
    </div>
  )

  return (
    <EditorSection id="quote-signers" title="Signing">
      <div className="flex flex-col gap-8">
        <div className="flex flex-col gap-1.5">
          <IslandLabel>Signers</IslandLabel>
          {/* Two sides, signing in turn: the customer's signers (any order among them), then
              your team's countersigners, once every customer signer has signed. */}
          <Island>
            {dealFields && (
              <>
                {groupHead('Customer', 'Signs first')}
                {recipients.fields.map((field, index) => (
                  <div key={field.id} className={cn(ISLAND_ROW, 'items-start')}>
                    {person(index, 'customer')}
                    <div className="grid min-w-0 flex-1 grid-cols-1 gap-2 @md:grid-cols-2">
                      <InputFormField
                        name={`recipients.${index}.name`}
                        control={control}
                        placeholder="Name"
                        aria-label={`Signer ${index + 1} name`}
                      />
                      <InputFormField
                        name={`recipients.${index}.email`}
                        control={control}
                        type="email"
                        placeholder="email@company.com"
                        aria-label={`Signer ${index + 1} email`}
                      />
                    </div>
                    <RemoveButton
                      label="Remove signer"
                      disabled={recipients.fields.length === 1}
                      onClick={() => {
                        recipients.remove(index)
                        onRecipientsChange()
                      }}
                    />
                  </div>
                ))}
                {addSigner && (
                  <IslandFoot>
                    <IntentUpsell
                      gate={entitlementCodes.CPQ}
                      title="Several signers"
                      inUse={signersInUse}
                      sandboxPath="quotes/create"
                    >
                      {held => (
                        <Button
                          type="button"
                          variant="secondary"
                          size="sm"
                          hasIcon
                          className={cn('h-7 pl-1.5 pr-2.5', ADD_BUTTON)}
                          onClick={
                            held
                              ? () => {
                                  recipients.append({ name: '', email: '' })
                                  onRecipientsChange()
                                }
                              : undefined
                          }
                        >
                          <Plus size={14} />
                          Add signer
                        </Button>
                      )}
                    </IntentUpsell>
                  </IslandFoot>
                )}
              </>
            )}
            {(countersignerGate !== 'hidden' || v2.countersigners.length > 0) && (
              <>
                {groupHead('Your team', 'Countersigns once the customer has signed')}
                {v2.countersigners.map((signer, index) => (
                  <div key={`counter-${index}`} className={cn(ISLAND_ROW, 'items-start')}>
                    {person(index, 'counter')}
                    <div className="flex min-w-0 flex-1 flex-col gap-2">
                      <div className="grid min-w-0 grid-cols-1 gap-2 @lg:grid-cols-3">
                        <Input
                          value={signer.name}
                          onChange={e => updateCountersigner(index, { name: e.target.value })}
                          placeholder="Name"
                          aria-label={`Countersigner ${index + 1} name`}
                        />
                        <Input
                          type="email"
                          value={signer.email}
                          onChange={e => updateCountersigner(index, { email: e.target.value })}
                          placeholder="Email"
                          aria-label={`Countersigner ${index + 1} email`}
                        />
                        <Input
                          value={signer.title}
                          onChange={e => updateCountersigner(index, { title: e.target.value })}
                          placeholder="Title (optional)"
                          aria-label={`Countersigner ${index + 1} title`}
                        />
                      </div>
                      {/* When their signature goes on: once they sign after the customer, or set as
                          soon as the customer has signed (signed ahead, as it were). */}
                      <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                        Signs
                        <Tabs
                          value={signer.automatic ? 'automatic' : 'after'}
                          onValueChange={value =>
                            updateCountersigner(index, { automatic: value === 'automatic' })
                          }
                        >
                          <TabsList
                            variant="field"
                            aria-label={`When countersigner ${index + 1} signs`}
                            className="max-w-full"
                          >
                            <TabsTrigger value="after">After the customer</TabsTrigger>
                            <TabsTrigger value="automatic">Pre-signed, automatically</TabsTrigger>
                          </TabsList>
                        </Tabs>
                      </div>
                    </div>
                    <RemoveButton
                      label="Remove countersigner"
                      onClick={() => setCountersigners(list => list.filter((_, i) => i !== index))}
                    />
                  </div>
                ))}
                {countersignerGate !== 'hidden' && (
                  <IslandFoot className="items-center">
                    <IntentUpsell
                      gate={entitlementCodes.CPQ}
                      title="Countersigners"
                      inUse={countersignersInUse}
                      sandboxPath="quotes/create"
                    >
                      {held =>
                        held ? (
                          <AddMenuButton
                            label="Add countersigner"
                            open={addingCounter}
                            onOpenChange={setAddingCounter}
                            className="h-7 pl-1.5 pr-2.5"
                          >
                            <Command>
                              <CommandInput placeholder="Search your team…" />
                              <CommandList>
                                <CommandEmpty>No team member matches.</CommandEmpty>
                                {team.length > 0 && (
                                  <CommandGroup heading="Your team">
                                    {team.map(person => (
                                      <CommandItem
                                        key={person.id}
                                        value={`${person.name} ${person.email}`}
                                        onSelect={() =>
                                          addCountersigner({
                                            name: person.name || person.email,
                                            email: person.email,
                                          })
                                        }
                                      >
                                        <span className="min-w-0 flex-1 truncate">
                                          {person.name || person.email}
                                          {person.you && (
                                            <span className="text-muted-foreground"> (you)</span>
                                          )}
                                        </span>
                                        {person.name && (
                                          <span className="shrink-0 truncate text-xs text-muted-foreground">
                                            {person.email}
                                          </span>
                                        )}
                                      </CommandItem>
                                    ))}
                                  </CommandGroup>
                                )}
                                <CommandSeparator />
                                <CommandGroup>
                                  <CommandItem
                                    value="__someone-else__"
                                    forceMount
                                    onSelect={() => addCountersigner({ name: '', email: '' })}
                                  >
                                    <UserPlus className="text-muted-foreground" />
                                    Someone else…
                                  </CommandItem>
                                </CommandGroup>
                              </CommandList>
                            </Command>
                          </AddMenuButton>
                        ) : (
                          // Locked: the same button, opening the upsell instead of the team list.
                          <Button
                            type="button"
                            variant="secondary"
                            size="sm"
                            hasIcon
                            className={cn(ADD_BUTTON, 'h-7 pl-1.5 pr-2.5')}
                          >
                            <Plus size={14} />
                            Add countersigner
                          </Button>
                        )
                      }
                    </IntentUpsell>
                    {v2.countersigners.length === 0 && (
                      <span className="px-1.5 text-xs text-muted-foreground">Optional</span>
                    )}
                  </IslandFoot>
                )}
              </>
            )}
          </Island>
        </div>

        <div className="flex flex-col gap-1.5">
          <IslandLabel>Signing</IslandLabel>
          <div className={cn(CONTAINER, 'px-3.5')}>
            <div className="[&>div]:py-[13px] [&>div+div]:border-t-[0.5px] [&>div+div]:border-foreground/[0.08]">
              <SettingsRow label="Signature" stacked>
                <ChoiceCards
                  value={v2.signatureLevel === QuoteSignatureLevel.VERIFIED ? 'verified' : 'simple'}
                  onChange={level =>
                    setV2(prev => ({
                      ...prev,
                      signatureLevel:
                        level === 'verified'
                          ? QuoteSignatureLevel.VERIFIED
                          : QuoteSignatureLevel.SIMPLE,
                    }))
                  }
                  options={[
                    {
                      value: 'simple',
                      label: 'Simple',
                      hint: LEVEL_HELP[QuoteSignatureLevel.SIMPLE],
                    },
                    ...(allowVerified === 'hidden'
                      ? []
                      : [
                          {
                            value: 'verified' as const,
                            label: 'Verified',
                            hint: LEVEL_HELP[QuoteSignatureLevel.VERIFIED],
                            badge: allowVerified === 'locked' ? <PlanLockChip /> : undefined,
                            disabled: allowVerified !== 'open',
                          },
                        ]),
                  ]}
                  className="mt-1.5"
                />
              </SettingsRow>
              {expiry && (
                <SettingsRow label="Expires" hint="After this it can no longer be signed.">
                  {expiry}
                </SettingsRow>
              )}
            </div>
          </div>
        </div>

        <CollapsibleItem
          title="Advanced"
          summary={[
            v2.consentText.trim() ? 'Custom acceptance statement' : 'Default acceptance statement',
            ...(allowCustomerActions === 'hidden'
              ? []
              : [
                  Object.values(v2.customerActions).every(Boolean)
                    ? 'all customer actions on'
                    : 'some customer actions off',
                ]),
          ].join(' · ')}
        >
          <div className="flex flex-col">
            <SettingsRow
              label="Acceptance statement"
              hint="What signers agree to, shown and stored exactly. Empty: the default."
              htmlFor="quoteConsentText"
              stacked
            >
              <Textarea
                id="quoteConsentText"
                value={v2.consentText}
                onChange={e => setV2(prev => ({ ...prev, consentText: e.target.value }))}
                placeholder={defaultConsentText(v2.attachments.length > 0)}
                rows={2}
              />
            </SettingsRow>
            {allowCustomerActions !== 'hidden' &&
              CUSTOMER_ACTIONS.map(({ key, label }) => (
                <SettingsRow
                  key={key}
                  label={
                    <span className="flex items-center gap-2">
                      {label}
                      {allowCustomerActions === 'locked' && <PlanLockChip />}
                    </span>
                  }
                  hint="The customer can do this in the portal."
                >
                  <div className="flex justify-end">
                    <Switch
                      id={`quoteCustomerAction-${key}`}
                      aria-label={label}
                      disabled={allowCustomerActions !== 'open'}
                      checked={v2.customerActions[key]}
                      onCheckedChange={checked =>
                        setV2(prev => ({
                          ...prev,
                          customerActions: { ...prev.customerActions, [key]: checked },
                        }))
                      }
                    />
                  </div>
                </SettingsRow>
              ))}
            {afterSigning}
          </div>
        </CollapsibleItem>
        {after}
      </div>
    </EditorSection>
  )
}

/** × to remove a signer. */
const RemoveButton = ({
  label,
  onClick,
  disabled,
}: {
  label: string
  onClick: () => void
  disabled?: boolean
}) => (
  <button
    type="button"
    aria-label={label}
    title={label}
    onClick={onClick}
    disabled={disabled}
    className={cn(ROW_MENU, 'mt-0.5 disabled:opacity-40')}
  >
    <X size={14} />
  </button>
)
