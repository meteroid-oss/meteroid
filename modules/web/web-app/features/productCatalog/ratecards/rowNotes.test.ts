import { describe, expect, it } from 'vitest'

import { filterRows, groupRows, mergeRowNotes } from './rowNotes'

import type { Row } from './rateTable'
import type { RateCardRowFilter } from '@/edition/types'

const row = (key: string[], extra: Partial<Row> = {}): Row => ({
  id: key.join('\u0001'),
  key,
  anyOther: key.every(part => part === '*'),
  cells: {},
  ...extra,
})

const rows: Row[] = [
  row(['claude-sonnet-4', 'input']),
  row(['gpt-4o', 'input']),
  row(['my-model', 'input']),
  row(['new'], { id: 'new-1', added: true }),
  row(['*', '*']),
]

const provider: Record<string, string> = {
  'claude-sonnet-4': 'Anthropic',
  'gpt-4o': 'OpenAI',
}

const notes = mergeRowNotes([
  {
    note: key => ({ group: provider[key[0]] ?? 'Custom' }),
    groups: ['Anthropic', 'OpenAI', 'Custom'],
    filters: [],
  },
  undefined,
])

const pinned: RateCardRowFilter = {
  id: 'source',
  label: 'Source',
  options: [{ value: 'pinned', label: 'Pinned' }],
  test: key => key[0] === 'gpt-4o',
}

const keys = (shown: Row[]) => shown.map(r => r.key[0])

describe('rate card rows', () => {
  it('leaves every row when nothing narrows them', () => {
    expect(filterRows(rows, { search: '', chosen: {} }, [pinned], notes.note, () => false)).toBe(
      rows
    )
  })

  it('searches keys and groups, ignoring case', () => {
    const shown = filterRows(rows, { search: 'GPT', chosen: {} }, [], notes.note, () => false)
    expect(keys(shown)).toEqual(['gpt-4o'])
    const byGroup = filterRows(
      rows,
      { search: 'anthropic', chosen: {} },
      [],
      notes.note,
      () => false
    )
    expect(keys(byGroup)).toEqual(['claude-sonnet-4'])
  })

  it('keeps a row in the draft whatever the filters', () => {
    const staged = (r: Row) => r.added === true || r.key[0] === 'my-model'
    const shown = filterRows(
      rows,
      { search: '', chosen: { source: ['pinned'] } },
      [pinned],
      notes.note,
      staged
    )
    expect(keys(shown)).toEqual(['gpt-4o', 'my-model', 'new'])
  })

  it('groups rows in the order given, the draft and Anything else last', () => {
    const groups = groupRows(rows, r => notes.note(r.key)?.group, notes.groups)
    expect(groups.map(g => g.label)).toEqual(['Anthropic', 'OpenAI', 'Custom', undefined])
    expect(keys(groups[3].rows)).toEqual(['new', '*'])
  })

  it('lists rows ungrouped when no note names a group', () => {
    expect(groupRows(rows, () => undefined, [])).toEqual([{ rows }])
  })
})
