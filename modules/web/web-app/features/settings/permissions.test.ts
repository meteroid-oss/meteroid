import { describe, expect, it } from 'vitest'

import { ROLE_TEMPLATES, grants, groupLabel, roleTemplateCodes } from './permissions'

describe('grants', () => {
  it('reads come with their manage', () => {
    expect(grants(['catalog:manage'], 'catalog:read')).toBe(true)
    expect(grants(['catalog:read'], 'catalog:manage')).toBe(false)
    expect(grants(['developers:manage'], 'developers:read')).toBe(true)
    expect(grants(['billing:settings:manage'], 'billing:settings:read')).toBe(true)
  })

  it('sending invoices reads them, without editing or paying them', () => {
    const sender = ['billing:invoices:send']
    expect(grants(sender, 'billing:invoices:read')).toBe(true)
    expect(grants(sender, 'billing:invoices:manage')).toBe(false)
    expect(grants(sender, 'billing:payments:manage')).toBe(false)
    expect(grants(['billing:invoices:manage'], 'billing:invoices:send')).toBe(false)
  })

  it('a split does not leak across areas', () => {
    const settings = ['settings:manage']
    expect(grants(settings, 'developers:read')).toBe(false)
    expect(grants(settings, 'policies:read')).toBe(false)
    expect(grants(settings, 'billing:settings:read')).toBe(false)
  })
})

describe('roleTemplateCodes', () => {
  const available = [
    'customers:read',
    'customers:manage',
    'billing:invoices:read',
    'billing:invoices:send',
    'developers:read',
    'developers:manage',
    'events:read',
    'catalog:read',
  ]
  const template = (name: string) => ROLE_TEMPLATES.find(t => t.name === name)!

  it('keeps only the codes the server lists', () => {
    expect(roleTemplateCodes(template('Developer'), available)).toEqual([
      'customers:read',
      'developers:manage',
      'events:read',
      'catalog:read',
    ])
  })

  it('read-only is every listed read', () => {
    expect(roleTemplateCodes(template('Read-only'), available)).toEqual([
      'customers:read',
      'billing:invoices:read',
      'developers:read',
      'events:read',
      'catalog:read',
    ])
  })
})

describe('groupLabel', () => {
  it('names the alerts codes Signals', () => {
    expect(groupLabel('alerts')).toBe('Signals')
  })
})
