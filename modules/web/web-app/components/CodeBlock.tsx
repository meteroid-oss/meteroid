import { cn } from '@md/ui'
import { Fragment, type ReactNode, useMemo } from 'react'

/**
 * A JavaScript snippet set as code: JetBrains Mono (`mt-code`), line numbers, and quiet colours
 * per token (keywords, strings, keys, calls). The lines keep their breaks and scroll sideways
 * rather than wrap. The tokenizer knows only what the app's snippets use; anything else reads
 * as plain code.
 */
export const CodeBlock = ({
  code,
  className,
  'aria-label': ariaLabel,
}: {
  code: string
  className?: string
  'aria-label'?: string
}) => {
  const lines = useMemo(() => code.split('\n').map(highlight), [code])
  return (
    <pre
      aria-label={ariaLabel}
      className={cn(
        'mt-code overflow-x-auto text-[12px] leading-[20px] text-foreground/85',
        className
      )}
    >
      <code className="grid grid-cols-[auto_1fr] gap-x-4">
        {lines.map((tokens, i) => (
          <Fragment key={i}>
            <span aria-hidden className="select-none text-right text-faint-foreground">
              {i + 1}
            </span>
            <span className="whitespace-pre">{tokens.length > 0 ? tokens : ' '}</span>
          </Fragment>
        ))}
      </code>
    </pre>
  )
}

const KEYWORDS = new Set([
  'const',
  'let',
  'var',
  'await',
  'async',
  'return',
  'new',
  'function',
  'if',
  'else',
  'true',
  'false',
  'null',
  'undefined',
])

const TONE = {
  keyword: 'text-tag-info',
  string: 'text-tag-success',
  key: 'text-foreground',
  call: 'text-tag-warning',
  number: 'text-tag-warning',
  punctuation: 'text-muted-foreground',
  comment: 'text-faint-foreground italic',
} as const

type Tone = keyof typeof TONE

/** One line into coloured tokens. A template literal's `${…}` reads as code inside the string. */
const highlight = (line: string): ReactNode[] => {
  const out: ReactNode[] = []
  const push = (text: string, tone?: Tone) =>
    out.push(
      tone ? (
        <span key={out.length} className={TONE[tone]}>
          {text}
        </span>
      ) : (
        text
      )
    )

  let i = 0
  while (i < line.length) {
    const rest = line.slice(i)
    const ch = line[i]

    if (rest.startsWith('//')) {
      push(rest, 'comment')
      break
    }
    if (ch === "'" || ch === '"') {
      const end = line.indexOf(ch, i + 1)
      const stop = end === -1 ? line.length : end + 1
      push(line.slice(i, stop), 'string')
      i = stop
      continue
    }
    if (ch === '`') {
      // The string's text, with each `${…}` as code.
      let j = i + 1
      let chunk = '`'
      while (j < line.length && line[j] !== '`') {
        if (line.startsWith('${', j)) {
          const close = line.indexOf('}', j)
          const end = close === -1 ? line.length : close
          if (chunk) push(chunk, 'string')
          chunk = ''
          push('${', 'punctuation')
          out.push(<span key={out.length}>{highlight(line.slice(j + 2, end))}</span>)
          if (close !== -1) push('}', 'punctuation')
          j = end + 1
          continue
        }
        chunk += line[j]
        j++
      }
      if (j < line.length) chunk += '`'
      if (chunk) push(chunk, 'string')
      i = j + 1
      continue
    }
    const word = /^[A-Za-z_$][\w$]*/.exec(rest)
    if (word) {
      const w = word[0]
      const after = line.slice(i + w.length)
      if (KEYWORDS.has(w)) push(w, 'keyword')
      else if (/^\s*:(?!:)/.test(after) && !/^\s*\?/.test(after)) push(w, 'key')
      else if (/^\s*\(/.test(after)) push(w, 'call')
      else push(w)
      i += w.length
      continue
    }
    const number = /^\d+(\.\d+)?/.exec(rest)
    if (number) {
      push(number[0], 'number')
      i += number[0].length
      continue
    }
    if (/[{}()[\],.:;=]/.test(ch)) {
      push(ch, 'punctuation')
      i++
      continue
    }
    push(ch)
    i++
  }
  return out
}
