import { describe, expect, it } from 'vitest'

import { parseBlocks } from '@/features/quotes/detail/QuoteMarkdown'

describe('parseBlocks', () => {
  it('keeps the numbers written, across split lists', () => {
    expect(parseBlocks('1. Purpose\nText\n2. Fees\n\n7) Term\n1234567890. not a list')).toEqual([
      { kind: 'ol', items: [{ number: 1, text: 'Purpose' }] },
      { kind: 'p', lines: ['Text'] },
      { kind: 'ol', items: [{ number: 2, text: 'Fees' }] },
      { kind: 'ol', items: [{ number: 7, text: 'Term' }] },
      { kind: 'p', lines: ['1234567890. not a list'] },
    ])
  })

  it('keeps blank lines past the first between blocks', () => {
    expect(parseBlocks('\n\nOne\n\n\n\nTwo\n- a\n\n\n- b\n\n\n')).toEqual([
      { kind: 'p', lines: ['One'] },
      { kind: 'blank' },
      { kind: 'blank' },
      { kind: 'p', lines: ['Two'] },
      { kind: 'ul', items: ['a'] },
      { kind: 'blank' },
      { kind: 'ul', items: ['b'] },
    ])
  })
})
