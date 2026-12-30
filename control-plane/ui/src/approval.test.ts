import { describe, expect, it } from 'vitest'
import { answersOf, argsText, askedBy, askLine, askOf, commandGroup } from './approval'
import { opens, rowButtons } from './first'
import type { AttentionItem } from './types'

const item = (call: AttentionItem['call'], over: Partial<AttentionItem> = {}): AttentionItem => ({
  id: 'i', activity_id: 'a', project_id: 'p', source: 'harness', kind: 'approval', severity: 'critical', title: 'Call shell::fs::rm', description: null,
  subject: { type: 'function_id', value: 'shell::fs::rm' }, actions: [{ id: 'approve', label: 'Approve' }, { id: 'deny', label: 'Deny' }], state: 'open', created_at: 1, call, ...over,
})
const call = (o: Partial<NonNullable<AttentionItem['call']>> = {}) => ({ function_id: 'shell::fs::rm', words: null, arguments: null, asked_by: null, ...o })

describe('what an approval would do', () => {
  it("is said in the machine's words, with who asks", () => {
    const rm = item(call({ words: 'Delete loja-api/testes/dist, with everything in it', arguments: '{"path":"/w/loja-api/testes/dist"}', asked_by: 'Testes de integração' }))
    expect(askOf(rm)).toEqual({ words: 'delete loja-api/testes/dist, with everything in it', fn: null, args: null, blind: false })
    expect(askedBy(rm, 'Agent session')).toBe('Testes de integração')
    expect(askLine(rm)).toBe('Delete loja-api/testes/dist, with everything in it')
    expect(answersOf(rm).map((a) => a.id)).toEqual(['approve', 'deny'])
  })
  it('without words it is the function and its arguments', () => {
    const rm = item(call({ arguments: '{"path":"testes/dist","recursive":true}' }))
    expect(askOf(rm)).toEqual({ words: null, fn: 'shell::fs::rm', args: 'path: testes/dist, recursive: true', blind: false })
    expect(askLine(rm)).toBe('shell::fs::rm · path: testes/dist, recursive: true')
    expect(askedBy(rm, 'Agent session')).toBe('Agent session')
  })
  it('a name alone is not approved from here: it leads to the chat', () => {
    for (const blind of [item(undefined), item(null), item(call())]) {
      expect(askOf(blind)?.blind).toBe(true)
      expect(answersOf(blind).map((a) => a.id)).toEqual(['open_chat', 'deny'])
    }
  })
  it('a call that does more than its words say has the way to the whole call beside Approve', () => {
    const many = item(call({ words: 'Delete dist, tmp and 14 more', cut: true }))
    expect(answersOf(many).map((a) => a.label)).toEqual(['Approve', 'See all of it', 'Deny'])
    expect(rowButtons(many).map((b) => [b.label, opens(b)])).toEqual([['Approve', false], ['See all of it', true], ['Deny', false]])
    expect(answersOf(item(call({ words: 'Delete dist (12 characters left out)', cut: false }))).map((a) => a.label)).toEqual(['Approve', 'Deny'])
    expect(answersOf(item(call({ cut: true }))).map((a) => a.label)).toEqual(['Open chat', 'Deny'])
  })
  it('what the control plane asks, and any other kind, keeps its own title', () => {
    expect(askOf(item(null, { subject: null, title: 'An agent wants to stop 2 activities' }))).toBeNull()
    expect(askOf(item(call({ words: 'Read a' }), { kind: 'question' }))).toBeNull()
    expect(answersOf(item(null, { subject: null })).map((a) => a.id)).toEqual(['approve', 'deny'])
    // Its activity is what would stop, not who asks: "Dev server wants to stop Dev server" would be wrong, and so would its chat.
    const stop = item(call({ function_id: null, words: 'Stop “Dev server” and 3 more', cut: true }), { source: 'control-plane', subject: { type: 'command', value: 'stop' }, title: 'An agent wants to stop 8 activities' })
    expect(askOf(stop)).toBeNull()
    expect(askLine(stop)).toBeNull()
    expect(askedBy(stop, 'Dev server')).toBe('An agent')
    // The list of what would stop opens in the row; when the sentence has it all, there is nothing more to see.
    expect(rowButtons(stop).map((b) => [b.action.id, b.label, opens(b)])).toEqual([['approve', 'Approve', false], ['see_list', 'See all of it', true], ['deny', 'Deny', false]])
    expect(answersOf({ ...stop, call: { ...call(), function_id: null, words: 'Stop “Dev server”' } }).map((a) => a.id)).toEqual(['approve', 'deny'])
    // A provider's own approval has no list to open.
    expect(answersOf({ ...stop, source: 'release', subject: null }).map((a) => a.id)).toEqual(['approve', 'deny'])
  })
  it('what waits in a conversation and is answered nowhere else has the way there, as a message another session sent', () => {
    const held = item(null, {
      kind: 'action_required', activity_kind: 'agent.session', subject: null, actions: [],
      title: 'Message from Release checklist: read it in the conversation to deliver or decline it',
    })
    expect(rowButtons(held).map((b) => [b.action.id, b.label, opens(b)])).toEqual([['open_chat', 'Open chat', true]])
    // One that is answered here, as a fix to deploy, keeps its own.
    expect(answersOf({ ...held, actions: [{ id: 'deploy', label: 'Deploy' }] }).map((a) => a.id)).toEqual(['deploy'])
    expect(answersOf({ ...held, activity_kind: 'workflow.run' })).toEqual([])
  })
  it('lists all a command would touch, each with its project', () => {
    const group = commandGroup('stop', [
      { activity_id: 'a', name: 'Dev server', kind: 'shell.job', project_id: 'p' },
      { activity_id: 'b', name: '', label: 'Agent session', kind: 'agent.session', project_id: null },
      { activity_id: 'c', name: 'Daily report', kind: 'schedule', project_id: 'p', effect: 'deleted' },
    ], (id) => (id === 'p' ? 'Project X' : null))
    expect(group).toMatchObject({ effect: 'stop', n: 3, word: 'will stop' })
    expect(group.items.map((i) => [i.name, i.note, i.kind])).toEqual([['Dev server', 'Project X', 'shell'], ['Agent session', 'No project', 'agent'], ['Daily report', "Project X · won't run again", 'schedule']])
  })
  it('reads the arguments however they come', () => {
    expect(argsText('{}')).toBe('no arguments')
    expect(argsText('{"files":["a","b"],"n":2}')).toBe('files: ["a","b"], n: 2')
    expect(argsText('{"content":"cut in the mid')).toBe('{"content":"cut in the mid')
  })
})
