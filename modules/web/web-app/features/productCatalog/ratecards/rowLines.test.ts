import { describe, expect, it } from 'vitest'

import { emptyDraft, type Row, unratedAfter } from './rateTable'
import { patternsElsewhere } from './rowLines'
import { groupLines } from './rowNotes'

const row = (key: string[], rate?: string): Row => ({
  id: key.join('\u0001'),
  key,
  anyOther: key.every(p => p === '*'),
  cells: rate ? { USD: { rate, scheduled: [] } } : {},
})

describe('a large card', () => {
  // The card's rows: gpt-5 input and output, claude input, mistral input.
  const patterns = [
    {
      dimension: 'model',
      patterns: [
        { pattern: 'claude', rows: 1 },
        { pattern: 'gpt-5', rows: 2 },
        { pattern: 'mistral', rows: 1 },
      ],
    },
    {
      dimension: 'token_class',
      patterns: [
        { pattern: 'input', rows: 3 },
        { pattern: 'output', rows: 1 },
      ],
    },
  ]

  it('knows the patterns of the rows not loaded', () => {
    const loaded = [row(['gpt-5', 'input'], '1'), row(['gpt-5', 'output'], '2')]
    expect(patternsElsewhere(patterns, loaded)).toEqual([['claude', 'mistral'], ['input']])
  })

  it('leaves the unrated Anything else row out: the server never counted it', () => {
    const counted = [
      {
        dimension: 'model',
        patterns: [
          { pattern: '*', rows: 1 },
          { pattern: 'gpt-5', rows: 1 },
        ],
      },
      {
        dimension: 'token_class',
        patterns: [
          { pattern: 'input', rows: 1 },
          { pattern: 'output', rows: 1 },
        ],
      },
    ]
    // `*` · output is a row not loaded; `*` · `*` is the sheet's own, without a rate.
    const loaded = [row(['*', '*']), row(['gpt-5', 'input'], '1')]
    expect(patternsElsewhere(counted, loaded)).toEqual([['*'], ['output']])
  })

  it('warns of seen values only no row rates, loaded or not', () => {
    const loaded = [row(['gpt-5', 'input'], '1'), row(['gpt-5', 'output'], '2')]
    const seen = { model: ['gpt-5', 'claude', 'llama'], token_class: ['input', 'output'] }
    const elsewhere = patternsElsewhere(patterns, loaded)
    expect(unratedAfter(loaded, emptyDraft, ['model', 'token_class'], seen, elsewhere)).toEqual({
      values: [{ dimension: 'model', values: ['llama'] }],
    })
    // Removing gpt-5's output leaves output unrated: no other row rates it.
    const removed = { ...emptyDraft, removed: ['gpt-5\u0001output'] }
    expect(unratedAfter(loaded, removed, ['model', 'token_class'], seen, elsewhere)).toEqual({
      values: [
        { dimension: 'model', values: ['llama'] },
        { dimension: 'token_class', values: ['output'] },
      ],
    })
  })

  it('groups lines in the order given, then by name, lines of no group last', () => {
    const groupOf: Record<string, string> = { a: 'OpenAI', b: 'Anthropic', c: 'Mistral' }
    const groups = groupLines(['a', 'b', 'c', 'd'], line => groupOf[line], ['OpenAI'])
    expect(groups).toEqual([
      { label: 'OpenAI', lines: ['a'] },
      { label: 'Anthropic', lines: ['b'] },
      { label: 'Mistral', lines: ['c'] },
      { label: 'Other', lines: ['d'] },
    ])
    expect(groupLines(['a'], () => undefined, [])).toEqual([{ lines: ['a'] }])
  })
})
