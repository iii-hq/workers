import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { WorkSnapshot } from './api'
import type { MessageRowModel } from './model-messages'
import { type Picture, pictureOf, readPicture, rememberedOf, rowsOf, savePicture } from './picture'
import type { ActivitySummary, AttentionItem, SummaryResponse } from './types'

const NOW = new Date(2026, 5, 10, 14, 2).getTime()
const act = (id: string, over: Partial<ActivitySummary> = {}): ActivitySummary =>
  ({ id, kind: 'agent.session', label: 'Agent session', name: id, provider: 'harness', project_id: 'p', parent_id: null, observed_state: 'running', management: 'managed', reason: null, capabilities: ['stop'], attention_count: 0, ...over }) as ActivitySummary
const item = (id: string, over: Partial<AttentionItem>): AttentionItem => ({ id, activity_id: null, project_id: 'p', source: 'harness', kind: 'approval', severity: 'warning', title: null, description: null, actions: [], state: 'open', created_at: NOW, ...over })

const SECRETS = ['Is it live yet?', 'Which language?', 'Portuguese', 'rm -rf build', '/home/someone/site', 'shell::exec', 'It broke because', 'session-ref']
const work = {
  active: [
    act('Fix the release step', { started_from_ref: 'session-ref' }),
    act('Image optimization'),
    act('sh', { kind: 'shell.job', label: 'Shell job', name: 'rm -rf build', attributes: { cwd: '/home/someone/site' } }),
    act('daily', { kind: 'cron.schedule', provider: 'cron', label: 'Schedule', name: 'Daily report', observed_state: 'waiting', next_run_at: new Date(2026, 5, 11, 6, 0).getTime() }),
    act('w', { kind: 'worker.process', label: 'Worker', name: 'mail' }),
  ],
  completed: [act('Release', { kind: 'workflow.run', label: 'Workflow run', observed_state: 'failed', reason: 'It broke because of /home/someone/site' })],
  attention: [
    item('i1', { kind: 'question', activity_id: 'Fix the release step', title: 'Which language?', description: 'Which language?', actions: [{ id: 'answer', label: 'Answer', input: { type: 'choice', options: ['Portuguese'] } }] }),
    item('i2', { kind: 'failure', activity_id: 'Release', title: 'It broke because', subject: { type: 'function', value: 'shell::exec' } }),
  ],
  openAttention: 2,
  projects: [{ id: 'p', name: 'Project X', active_count: 1, attention_count: 1 }],
  status: { state: 'ready' },
  at: NOW,
} as unknown as WorkSnapshot
const messages = [{ itemId: 'm1', threadId: 't', who: 'Alex', channel: 'slack', where: '#general', firstLine: 'Is it live yet?', project: { id: 'p', name: 'Project X' }, at: NOW, count: 1 }] as MessageRowModel[]
const picture = (): Picture => pictureOf({ work, messages, summary: { at: NOW, window: { from: 0, to: NOW }, projects: [] } as unknown as SummaryResponse, machine: 'Machine name' })

describe('the last picture (contract 5.8.2)', () => {
  const stored = new Map<string, string>()
  const storage = { getItem: (k: string) => stored.get(k) ?? null, setItem: (k: string, v: string) => void stored.set(k, v), removeItem: (k: string) => void stored.delete(k) }
  beforeEach(() => vi.stubGlobal('localStorage', storage))
  afterEach(() => {
    stored.clear()
    vi.unstubAllGlobals()
  })

  it('keeps no text of a message, a question or an answer, no command and no path', () => {
    const kept = JSON.stringify(picture())
    for (const secret of SECRETS) expect(kept).not.toContain(secret)
    expect(kept).toContain('Fix the release step')
    expect(picture().work.active.find((a) => a.id === 'sh')?.name).toBe('Shell job')
  })

  it('gives the Console who waits first, then what is stuck, runs and rests', () => {
    expect(rowsOf(picture())).toEqual([
      { name: 'Alex', state: 'waits', detail: 'Waits for you' },
      { name: 'Fix the release step', state: 'waits', detail: 'Waits for you' },
      { name: 'Release', state: 'stuck', detail: 'Failed' },
      { name: 'Image optimization', state: 'running', detail: 'Running' },
      { name: 'Shell job', state: 'running', detail: 'Running' },
      { name: 'Daily report', state: 'idle', detail: 'Tomorrow at 06:00' },
    ])
    expect(rememberedOf(picture())).toMatchObject({ title: 'Machine name', at: NOW })
  })

  it('comes back from this browser, and not when it is too large, broken or of another version', () => {
    savePicture(picture())
    expect(readPicture()).toEqual(JSON.parse(JSON.stringify(picture())))
    const large = picture()
    savePicture({ ...large, work: { ...large.work, active: Array.from({ length: 4000 }, (_, i) => act(`agent ${i}`)) } })
    expect(readPicture()).toBeNull()
    localStorage.setItem('control-plane:last', '{"v":0}')
    expect(readPicture()).toBeNull()
    localStorage.setItem('control-plane:last', '{')
    expect(readPicture()).toBeNull()
  })

  it('goes without one where the browser refuses to store it', () => {
    vi.stubGlobal('localStorage', {
      ...storage,
      setItem: () => {
        throw new Error('QuotaExceededError')
      },
    })
    expect(() => savePicture(picture())).not.toThrow()
  })
})
