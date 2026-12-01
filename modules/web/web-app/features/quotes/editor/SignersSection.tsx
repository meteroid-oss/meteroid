import {
  Button,
  Input,
  InputFormField,
  Label,
  Switch,
  Textarea,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  cn,
} from '@md/ui'
import { Plus, Trash2 } from 'lucide-react'
import { useFieldArray, useFormContext } from 'react-hook-form'

import { RowActionButton } from '@/components/RowActionButton'
import { ToggleRow } from '@/components/ToggleRow'
import { FIELD_HINT, FIELD_LABEL } from '@/components/form/fieldStyles'
import {
  FrameEmpty,
  FrameFooter,
  framedList,
} from '@/features/customers/cards/ContainedTableSection'
import { Segmented } from '@/features/plans/charges/ChargeComposer'
import { defaultConsentText } from '@/features/quotes/detail/signers'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import { PlanLockChip } from '@/features/settings/components/PlanLockChip'
import { QuoteSignatureLevel } from '@/rpc/api/quotes/v1/models_pb'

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
}: SignersSectionProps) => {
  const { control } = useFormContext<QuoteFormValues>()
  const recipients = useFieldArray({ control, name: 'recipients' })

  const setCountersigners = (update: (list: CountersignerState[]) => CountersignerState[]) =>
    setV2(prev => ({ ...prev, countersigners: update(prev.countersigners) }))

  const updateCountersigner = (index: number, patch: Partial<CountersignerState>) =>
    setCountersigners(list => list.map((c, i) => (i === index ? { ...c, ...patch } : c)))

  return (
    <EditorSection id="quote-signers" title={dealFields ? 'Who signs' : 'Signing'}>
      <div className="flex flex-col gap-8">
        {dealFields && (
          <SignerGroup
            title="Recipients"
            description="The customer's signers. Each gets the quote by email."
          >
            <div className={framedList}>
              {recipients.fields.map((field, index) => (
                <div key={field.id} className="flex items-start gap-2 px-4 py-3">
                  <div className="grid flex-1 grid-cols-1 gap-2 @md:grid-cols-2">
                    <InputFormField
                      name={`recipients.${index}.name`}
                      control={control}
                      placeholder="Name"
                      aria-label={`Recipient ${index + 1} name`}
                    />
                    <InputFormField
                      name={`recipients.${index}.email`}
                      control={control}
                      type="email"
                      placeholder="email@company.com"
                      aria-label={`Recipient ${index + 1} email`}
                    />
                  </div>
                  <RowAction
                    label="Remove recipient"
                    disabled={recipients.fields.length === 1}
                    onClick={() => {
                      recipients.remove(index)
                      onRecipientsChange()
                    }}
                  />
                </div>
              ))}
              {allowMultipleRecipients !== 'hidden' && (
                <FrameFooter>
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    hasIcon
                    disabled={allowMultipleRecipients !== 'open'}
                    onClick={() => {
                      recipients.append({ name: '', email: '' })
                      onRecipientsChange()
                    }}
                  >
                    <Plus size={14} />
                    Add recipient
                  </Button>
                  {allowMultipleRecipients === 'locked' && <PlanLockChip />}
                </FrameFooter>
              )}
            </div>
          </SignerGroup>
        )}

        <SignerGroup
          title="Countersigners"
          description="Who signs for your side, after the customer."
        >
          <div className={framedList}>
            {v2.countersigners.length === 0 && <FrameEmpty>No countersigners.</FrameEmpty>}
            {v2.countersigners.map((signer, index) => (
              <div key={index} className="flex flex-col gap-2 px-4 py-3">
                <div className="flex items-start gap-2">
                  <div className="grid min-w-0 flex-1 grid-cols-1 gap-2 @lg:grid-cols-3">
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
                  <RowAction
                    label="Remove countersigner"
                    onClick={() => setCountersigners(list => list.filter((_, i) => i !== index))}
                  />
                </div>
                <label
                  htmlFor={`countersignerAutomatic${index}`}
                  className="flex cursor-pointer items-center gap-2 text-[13px] text-muted-foreground"
                >
                  <Switch
                    id={`countersignerAutomatic${index}`}
                    checked={signer.automatic}
                    onCheckedChange={checked => updateCountersigner(index, { automatic: checked })}
                  />
                  Signs automatically once the customer has signed
                </label>
              </div>
            ))}
            {allowCountersigners !== 'hidden' && (
              <FrameFooter>
                <Button
                  type="button"
                  variant="secondary"
                  size="sm"
                  hasIcon
                  disabled={allowCountersigners !== 'open'}
                  onClick={() =>
                    setCountersigners(list => [
                      ...list,
                      { name: '', email: '', title: '', automatic: false },
                    ])
                  }
                >
                  <Plus size={14} />
                  Add countersigner
                </Button>
                {allowCountersigners === 'locked' && <PlanLockChip />}
              </FrameFooter>
            )}
          </div>
        </SignerGroup>

        <SignerGroup title="Signature" description="How the signers sign, and what they agree to.">
          <div className="grid grid-cols-1 gap-4 @md:grid-cols-2">
            <div className="space-y-1">
              <Label className={cn(FIELD_LABEL, 'flex items-center gap-2')}>
                Level
                {allowVerified === 'locked' && <PlanLockChip />}
              </Label>
              <div>
                <Segmented<'simple' | 'verified'>
                  label="Signature level"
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
                    { value: 'simple', label: 'Simple' },
                    ...(allowVerified === 'hidden'
                      ? []
                      : [
                          {
                            value: 'verified' as const,
                            label: 'Verified',
                            disabled: allowVerified !== 'open',
                          },
                        ]),
                  ]}
                />
              </div>
              <p className={FIELD_HINT}>{LEVEL_HELP[v2.signatureLevel]}</p>
            </div>
            <div className="space-y-1 @md:col-span-2">
              <Label htmlFor="quoteConsentText" className={FIELD_LABEL}>
                Acceptance statement
              </Label>
              <Textarea
                id="quoteConsentText"
                value={v2.consentText}
                onChange={e => setV2(prev => ({ ...prev, consentText: e.target.value }))}
                placeholder={defaultConsentText(v2.attachments.length > 0)}
                rows={2}
              />
              <p className={FIELD_HINT}>What the signer agrees to. Empty: the text shown.</p>
            </div>
          </div>
        </SignerGroup>

        {allowCustomerActions !== 'hidden' && (
          <SignerGroup
            title="Customer can"
            aside={allowCustomerActions === 'locked' && <PlanLockChip />}
          >
            <div className={framedList}>
              {CUSTOMER_ACTIONS.map(({ key, label }) => (
                <ToggleRow
                  key={key}
                  id={`quoteCustomerAction-${key}`}
                  label={label}
                  disabled={allowCustomerActions !== 'open'}
                  checked={v2.customerActions[key]}
                  onCheckedChange={checked =>
                    setV2(prev => ({
                      ...prev,
                      customerActions: { ...prev.customerActions, [key]: checked },
                    }))
                  }
                />
              ))}
            </div>
          </SignerGroup>
        )}
      </div>
    </EditorSection>
  )
}

/** A group of the section: its name and what it is for, then its rows. */
const SignerGroup = ({
  title,
  description,
  aside,
  children,
}: {
  title: string
  description?: string
  aside?: ReactNode
  children: ReactNode
}) => (
  <div className="flex flex-col gap-3">
    <div className="flex flex-col gap-0.5">
      <h3 className="flex items-center gap-2 text-sm font-medium text-foreground">
        {title}
        {aside}
      </h3>
      {description && <p className="text-[13px] text-muted-foreground">{description}</p>}
    </div>
    {children}
  </div>
)

/** A row's remove action, named by its tooltip. */
const RowAction = ({
  label,
  onClick,
  disabled,
}: {
  label: string
  onClick: () => void
  disabled?: boolean
}) => (
  <Tooltip>
    <TooltipTrigger asChild>
      <RowActionButton
        aria-label={label}
        onClick={onClick}
        disabled={disabled}
        className="mt-1 shrink-0"
      >
        <Trash2 />
      </RowActionButton>
    </TooltipTrigger>
    <TooltipContent>{label}</TooltipContent>
  </Tooltip>
)
