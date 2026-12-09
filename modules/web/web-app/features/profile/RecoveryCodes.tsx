import { Button, cn } from '@md/ui'
import { CheckIcon, CopyIcon, DownloadIcon } from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'

import { copyToClipboard, downloadText } from '@/lib/helpers'

export const RecoveryCodes = ({ codes, className }: { codes: string[]; className?: string }) => {
  const [copied, setCopied] = useState(false)
  const text = codes.join('\n')

  const copy = () =>
    copyToClipboard(text, () => {
      setCopied(true)
      toast.success('Recovery codes copied')
      setTimeout(() => setCopied(false), 2000)
    })

  const download = () =>
    downloadText(
      `Meteroid recovery codes\nEach code can be used once.\n\n${text}\n`,
      'meteroid-recovery-codes.txt'
    )

  return (
    <div className={cn('space-y-2', className)}>
      <pre
        className={cn(
          'rounded-lg border-[0.5px] border-foreground/13 bg-inset px-4 py-3',
          'font-mono text-[13px] leading-7 select-all'
        )}
      >
        {text}
      </pre>
      <div className="flex gap-2">
        <Button type="button" variant="outline" size="sm" hasIcon onClick={copy}>
          {copied ? <CheckIcon size={14} /> : <CopyIcon size={14} />}
          {copied ? 'Copied' : 'Copy'}
        </Button>
        <Button type="button" variant="outline" size="sm" hasIcon onClick={download}>
          <DownloadIcon size={14} />
          Download .txt
        </Button>
      </div>
    </div>
  )
}
