import type { LexicalEditor } from 'lexical'
import { describe, expect, it } from 'vitest'
import { agentSlashTriggerFn, slashTriggerFn } from './SlashCommandsPlugin'

const editor = {} as LexicalEditor

describe('slashTriggerFn', () => {
  it('opens on a bare / and follows the slug', () => {
    expect(slashTriggerFn('/', editor)).toEqual({
      leadOffset: 0,
      matchingString: '',
      replaceableString: '/',
    })
    expect(slashTriggerFn('/compact', editor)?.matchingString).toBe('compact')
    expect(slashTriggerFn('/rev', editor)?.matchingString).toBe('rev')
    expect(slashTriggerFn('/skill:coder/index', editor)?.matchingString).toBe(
      'skill:coder/index',
    )
  })

  it('fires mid-sentence after whitespace or a paren, never inside a word', () => {
    expect(slashTriggerFn('please /rev', editor)).toEqual({
      leadOffset: 7,
      matchingString: 'rev',
      replaceableString: '/rev',
    })
    expect(slashTriggerFn('(/comp', editor)?.leadOffset).toBe(1)
    expect(slashTriggerFn('either/or', editor)).toBeNull()
  })

  it('takes letters of every language', () => {
    expect(slashTriggerFn('/résu', editor)?.matchingString).toBe('résu')
    expect(agentSlashTriggerFn('/日本', editor)?.matchingString).toBe('日本')
  })

  it('stays out of a typed path and closes once the slug is done', () => {
    expect(slashTriggerFn('/home/x', editor)).toBeNull()
    expect(slashTriggerFn('/compact ', editor)).toBeNull()
    expect(slashTriggerFn('a / b', editor)).toBeNull()
  })
})

describe('agentSlashTriggerFn', () => {
  it("follows another harness's namespaced command names", () => {
    expect(agentSlashTriggerFn('/plugin:', editor)?.matchingString).toBe(
      'plugin:',
    )
    expect(
      agentSlashTriggerFn('/mcp:server:prompt', editor)?.matchingString,
    ).toBe('mcp:server:prompt')
    expect(agentSlashTriggerFn('please /a.b', editor)).toEqual({
      leadOffset: 7,
      matchingString: 'a.b',
      replaceableString: '/a.b',
    })
    // iii's own menu has `/worker:name`, but no dot.
    expect(slashTriggerFn('/kanban:pl', editor)?.matchingString).toBe(
      'kanban:pl',
    )
    expect(slashTriggerFn('/a.b', editor)).toBeNull()
  })

  it('keeps the boundary and still stays out of a typed path', () => {
    expect(agentSlashTriggerFn('either/or', editor)).toBeNull()
    expect(agentSlashTriggerFn('/home/x', editor)).toBeNull()
    expect(agentSlashTriggerFn('/plugin:cmd ', editor)).toBeNull()
  })
})
