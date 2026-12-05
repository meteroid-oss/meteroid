import { Fragment, ReactNode } from 'react'

import { QuoteSection, QuoteSectionPlacement } from '@/rpc/api/quotes/v1/models_pb'

const INLINE =
  /(\*\*[^*]+\*\*|__[^_]+__|\*[^*\s][^*]*\*|_[^_\s][^_]*_|`[^`]+`|\[[^\]]+\]\([^)\s]+\))/g

const safeHref = (href: string) => (/^(https?:|mailto:)/i.test(href) ? href : undefined)

const renderInline = (text: string): ReactNode[] =>
  text.split(INLINE).map((part, i) => {
    if (!part) return null
    if (/^(\*\*|__).+(\*\*|__)$/.test(part)) return <strong key={i}>{part.slice(2, -2)}</strong>
    if (/^`.+`$/.test(part))
      return (
        <code key={i} className="rounded bg-muted px-1 text-[0.9em]">
          {part.slice(1, -1)}
        </code>
      )
    const link = part.match(/^\[([^\]]+)\]\(([^)\s]+)\)$/)
    if (link) {
      const href = safeHref(link[2])
      return href ? (
        <a key={i} href={href} target="_blank" rel="noopener noreferrer" className="underline">
          {link[1]}
        </a>
      ) : (
        <Fragment key={i}>{link[1]}</Fragment>
      )
    }
    if (/^([*_]).+\1$/.test(part)) return <em key={i}>{part.slice(1, -1)}</em>
    return <Fragment key={i}>{part}</Fragment>
  })

type Block =
  | { kind: 'heading'; level: number; text: string }
  | { kind: 'ul'; items: string[] }
  | { kind: 'ol'; items: { number: number; text: string }[] }
  | { kind: 'p'; lines: string[] }
  | { kind: 'blank' }

// Mirrors the PDF's reading (ee/modules/quote-documents/src/markdown.rs).
export const parseBlocks = (source: string): Block[] => {
  const blocks: Block[] = []
  let blanks = 0
  for (const raw of source.replace(/\r\n/g, '\n').split('\n')) {
    const line = raw.trimEnd()
    if (!line.trim()) {
      blanks += 1
      continue
    }
    if (blocks.length > 0) {
      for (let n = 1; n < blanks; n++) blocks.push({ kind: 'blank' })
    }
    const last = blanks === 0 ? blocks[blocks.length - 1] : undefined
    blanks = 0
    const heading = line.match(/^(#{1,6})\s+(.*)$/)
    const bullet = line.match(/^\s*[-*+]\s+(\S.*)$/)
    const numbered = line.match(/^\s*(\d{1,9})[.)]\s+(\S.*)$/)
    if (heading) {
      blocks.push({ kind: 'heading', level: heading[1].length, text: heading[2] })
    } else if (bullet) {
      if (last?.kind === 'ul') last.items.push(bullet[1])
      else blocks.push({ kind: 'ul', items: [bullet[1]] })
    } else if (numbered) {
      const item = { number: Number(numbered[1]), text: numbered[2] }
      if (last?.kind === 'ol') last.items.push(item)
      else blocks.push({ kind: 'ol', items: [item] })
    } else if (last?.kind === 'p') {
      last.lines.push(line)
    } else {
      blocks.push({ kind: 'p', lines: [line] })
    }
  }
  return blocks
}

export const QuoteMarkdown = ({ source, className }: { source: string; className?: string }) => (
  <div className={className ?? 'space-y-2 text-sm text-muted-foreground'}>
    {parseBlocks(source).map((block, i) => {
      switch (block.kind) {
        case 'heading':
          return (
            <p
              key={i}
              className={
                block.level <= 2 ? 'font-semibold text-foreground' : 'font-medium text-foreground'
              }
            >
              {renderInline(block.text)}
            </p>
          )
        case 'ul':
          return (
            <ul key={i} className="list-disc pl-5 space-y-1">
              {block.items.map((item, j) => (
                <li key={j}>{renderInline(item)}</li>
              ))}
            </ul>
          )
        case 'ol':
          return (
            <ol key={i} start={block.items[0].number} className="list-decimal pl-5 space-y-1">
              {block.items.map((item, j) => (
                <li key={j} value={item.number}>
                  {renderInline(item.text)}
                </li>
              ))}
            </ol>
          )
        case 'blank':
          return (
            <p key={i} aria-hidden>
              <br />
            </p>
          )
        case 'p':
          return (
            <p key={i}>
              {block.lines.map((l, j) => (
                <Fragment key={j}>
                  {j > 0 && <br />}
                  {renderInline(l)}
                </Fragment>
              ))}
            </p>
          )
      }
    })}
  </div>
)

export const QuoteSections = ({
  sections,
  placement,
}: {
  sections: QuoteSection[] | undefined
  placement: QuoteSectionPlacement
}) => {
  const matching = (sections ?? []).filter(s => s.placement === placement)
  if (matching.length === 0) return null
  return (
    <>
      {matching.map((section, i) => (
        <div key={i} className="mb-8">
          {section.title && <h3 className="font-semibold text-foreground mb-2">{section.title}</h3>}
          <QuoteMarkdown source={section.body} />
        </div>
      ))}
    </>
  )
}
