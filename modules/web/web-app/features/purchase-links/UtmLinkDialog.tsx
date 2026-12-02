import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  Form,
  InputFormField,
  Label,
} from '@md/ui'
import { useId } from 'react'
import { useWatch } from 'react-hook-form'
import { z } from 'zod'

import { CopyField } from '@/components/CopyToClipboard'
import { slotItems } from '@/edition'
import { useZodForm } from '@/hooks/useZodForm'

// The server keeps 500 characters of each value.
const utmValue = z.string().max(500, 'At most 500 characters')

const schema = z.object({
  source: utmValue,
  medium: utmValue,
  campaign: utmValue,
  content: utmValue,
  term: utmValue,
})

type UtmValues = z.infer<typeof schema>

const UTM_FIELDS = [
  { key: 'source', param: 'utm_source', placeholder: 'newsletter' },
  { key: 'medium', param: 'utm_medium', placeholder: 'email' },
  { key: 'campaign', param: 'utm_campaign', placeholder: 'spring-launch' },
  { key: 'content', param: 'utm_content', placeholder: 'hero-button' },
  { key: 'term', param: 'utm_term', placeholder: '' },
] as const satisfies readonly { key: keyof UtmValues; param: string; placeholder: string }[]

/** `url` with each filled value as its `utm_*` parameter, encoded; an empty one is left out. */
export const taggedUrl = (url: string, values: Partial<UtmValues>): string => {
  let tagged: URL
  try {
    tagged = new URL(url)
  } catch {
    return url
  }
  for (const field of UTM_FIELDS) {
    const value = values[field.key]?.trim()
    if (value) tagged.searchParams.set(field.param, value)
    else tagged.searchParams.delete(field.param)
  }
  return tagged.toString()
}

const noCampaigns = (): string[] => []

/** The purchase link's URL with UTM parameters, built as they are typed; nothing is stored. */
export const UtmLinkDialog = ({
  url,
  name,
  onClose,
}: {
  url: string
  name: string
  onClose: () => void
}) => {
  const methods = useZodForm({
    schema,
    mode: 'onChange',
    defaultValues: { source: '', medium: '', campaign: '', content: '', term: '' },
  })
  const values = useWatch({ control: methods.control })
  // The edition's modules are fixed at build time: the same hook runs on every render.
  const useCampaigns = slotItems('purchaseLinks.campaigns')[0]?.useCampaigns ?? noCampaigns
  const campaigns = useCampaigns()
  const campaignsId = useId()

  return (
    <Dialog open onOpenChange={open => !open && onClose()}>
      <DialogContent className="max-w-lg" aria-describedby={undefined}>
        <DialogHeader>
          <DialogTitle className="truncate">Campaign link · {name}</DialogTitle>
        </DialogHeader>
        <Form {...methods}>
          <form onSubmit={e => e.preventDefault()} className="grid grid-cols-2 gap-3">
            {UTM_FIELDS.map(field => (
              <InputFormField
                key={field.key}
                name={field.key}
                label={field.param}
                control={methods.control}
                placeholder={field.placeholder}
                autoComplete="off"
                list={field.key === 'campaign' && campaigns.length > 0 ? campaignsId : undefined}
                containerClassName={field.key === 'term' ? 'col-span-2' : undefined}
              />
            ))}
          </form>
        </Form>
        {campaigns.length > 0 && (
          <datalist id={campaignsId}>
            {campaigns.map(campaign => (
              <option key={campaign} value={campaign} />
            ))}
          </datalist>
        )}
        <div className="grid gap-1.5">
          <Label>URL</Label>
          <CopyField value={taggedUrl(url, values)} label="URL with UTM parameters" />
        </div>
      </DialogContent>
    </Dialog>
  )
}
