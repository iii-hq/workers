// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

/** An IDE worker's jobs, as far as a script meets them. */
interface Job {
  id: string
  status: string
  exit_code: number | null
  started_at_ms: number
  finished_at_ms: number | null
  stdout: string
  stderr: string
  stdout_truncated?: boolean
}
const engine = vi.hoisted(() => ({
  jobs: new Map<string, unknown>(),
  calls: [] as [string, Record<string, unknown>][],
  answer: {} as Record<string, () => unknown>,
  handlers: new Map<string, (payload: unknown) => void>(),
  observers: [] as { id: string; job?: string; target: string }[],
  connection: [] as ((state: string) => void)[],
}))
const notFound = { code: 'S211', message: 'no such job' }

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (id: string, payload: Record<string, unknown>) => {
      engine.calls.push([id, payload])
      const own = engine.answer[id]?.()
      if (own !== undefined) return own
      if (id === 'shell::exec_bg') {
        const job = newJob({ id: String(payload.job_id) })
        engine.jobs.set(job.id, job)
        return { job_id: job.id }
      }
      if (id === 'shell::list') return { jobs: [...engine.jobs.values()] }
      const job = engine.jobs.get(String(payload.job_id))
      if (!job) throw notFound
      return id === 'shell::status' ? { job } : { killed: true }
    },
    on: (id: string, handler: (payload: unknown) => void) => {
      engine.handlers.set(`${id}::tab`, handler)
      return () => engine.handlers.delete(`${id}::tab`)
    },
    observe: (
      source: { function_id: string; args?: { job_id: string } },
      target: string,
    ) => {
      const observer = {
        id: source.function_id,
        job: source.args?.job_id,
        target,
      }
      engine.observers.push(observer)
      return () => {
        engine.observers = engine.observers.filter((o) => o !== observer)
      }
    },
    addConnectionStateListener: (listener: (state: string) => void) => {
      engine.connection.push(listener)
      return () => {}
    },
  }),
}))

import {
  allowScripts,
  forgetAllowedHereForTests,
  isAllowed,
  type ScriptPlace,
} from './project-scripts'
import { lastLines } from './script-jobs'
import {
  allowScript,
  dismissScript,
  refuseScript,
  restoreScriptRuns,
  scriptRunsOf,
  seedScriptRunsForTests,
  startScript,
  stopScript,
} from './script-runs'

const shop = { id: 'p', folders: ['/w/shop'] }

function newJob(over: Partial<Job>): Job {
  return {
    id: 'job',
    status: 'running',
    exit_code: null,
    started_at_ms: Date.now(),
    finished_at_ms: null,
    stdout: '',
    stderr: '',
    ...over,
  }
}
const setup = {
  id: 'setup',
  name: 'Setup: all',
  command: 'echo "$HOME"; exit 3',
}
const place = async (): Promise<ScriptPlace> => ({
  cwd: '/w/a',
  env: { III_PROJECT_DIR: '/w' },
})
const run = (chatId = 'c1') => scriptRunsOf(chatId).at(-1)
const emit = (id: string, payload: unknown, job?: string) => {
  for (const observer of [...engine.observers])
    if (observer.id === id && observer.job === job)
      engine.handlers.get(observer.target)?.(payload)
}
/** The job ends, and the worker says so. */
function end(jobId: string, over: Partial<Job>) {
  const job = { ...(engine.jobs.get(jobId) as Job), ...over }
  engine.jobs.set(jobId, job)
  const { status, exit_code } = job
  emit(
    'shell::on-job-finished',
    { job_id: jobId, status, exit_code, duration_ms: 34_000 },
    jobId,
  )
}
const started = async (over = {}) => {
  const script = startScript({
    project: shop,
    chatId: 'c1',
    script: setup,
    place,
    ...over,
  })
  if (!script) throw new Error('not started')
  await vi.waitFor(() =>
    expect(engine.calls.some(([id]) => id === 'shell::exec_bg')).toBe(true),
  )
  await Promise.resolve()
  return script
}

beforeEach(() => {
  engine.jobs.clear()
  engine.calls.length = 0
  engine.answer = {}
  engine.handlers.clear()
  engine.observers = []
  engine.connection = []
  localStorage.clear()
  forgetAllowedHereForTests()
  allowScripts(shop, [setup])
  seedScriptRunsForTests([])
})
afterEach(() => vi.useRealTimers())

it('hands the command over as it was typed, and is told of the end first', async () => {
  let observed = 0
  engine.answer['shell::exec_bg'] = () => {
    observed = engine.observers.filter((o) => o.job).length
    return undefined
  }
  const { jobId } = await started()
  expect(observed).toBe(1)
  expect(engine.calls.at(-1)).toEqual([
    'shell::exec_bg',
    {
      job_id: jobId,
      started_for: 'c1',
      command: 'sh',
      args: ['-c', 'exec sh -c "$1" 2>&1', 'sh', setup.command],
      cwd: '/w/a',
      env: { III_PROJECT_DIR: '/w' },
    },
  ])
  expect(run()).toMatchObject({ name: 'Setup: all', state: 'running' })
  // The same script does not run twice at once in a chat.
  expect(
    startScript({ project: shop, chatId: 'c1', script: setup, place }),
  ).toBeNull()
})

it('ends with the event: how long it took, without asking for anything', async () => {
  const { jobId, ended } = await started()
  end(jobId, { status: 'finished', exit_code: 0 })
  await ended
  expect(run()).toMatchObject({ state: 'finished', durationMs: 34_000 })
  expect(engine.calls.some(([id]) => id === 'shell::status')).toBe(false)
  expect(engine.observers.some((o) => o.job)).toBe(false)
})

it('shows the last lines of a script that failed', async () => {
  const { jobId, ended } = await started()
  const stdout = `${Array.from({ length: 30 }, (_, i) => `line ${i}`).join('\n')}\n`
  end(jobId, { status: 'failed', exit_code: 3, stdout, stdout_truncated: true })
  await ended
  expect(run()).toMatchObject({ state: 'failed', exitCode: 3, cut: true })
  expect(run()?.output?.split('\n')).toHaveLength(12)
  expect(run()?.output).toMatch(/line 29$/)
  expect(lastLines('10%\r50%\r100%\r\ndone\n\n')).toBe('100%\ndone')
})

it('says why a script could not start', async () => {
  engine.answer['shell::exec_bg'] = () => {
    throw { code: 'S211', message: 'cwd does not exist' }
  }
  const { ended } = await started({ holds: true })
  await ended
  expect(run()).toMatchObject({ state: 'failed', holds: false })
  expect(run()?.error).toContain('cwd does not exist')
})

it('follows a job whose start was not answered', async () => {
  engine.answer['shell::exec_bg'] = () => {
    const id = String(engine.calls.at(-1)?.[1].job_id)
    engine.jobs.set(id, newJob({ id }))
    throw new Error('timed out')
  }
  const { jobId, ended } = await started()
  end(jobId, { status: 'finished', exit_code: 0 })
  await ended
  expect(run()?.state).toBe('finished')
})

it('stops a script, also one that is only being started', async () => {
  let go = () => {}
  const slow = () =>
    new Promise<ScriptPlace>((resolve) => {
      go = () => resolve({ cwd: '/w/a', env: {} })
    })
  const script = startScript({
    project: shop,
    chatId: 'c1',
    script: setup,
    place: slow,
  })
  const jobId = script?.jobId ?? ''
  const stop = stopScript(jobId)
  expect(run()?.state).toBe('stopping')
  go()
  await stop
  expect(engine.calls).toContainEqual(['shell::kill', { job_id: jobId }])
  end(jobId, { status: 'killed', stdout: 'its own', stderr: '' })
  await script?.ended
  expect(run()).toMatchObject({ state: 'stopped', output: undefined })
})

it('runs on when it could not be stopped, and says so', async () => {
  const { jobId } = await started()
  engine.answer['shell::kill'] = () => {
    throw { code: 'S216', message: 'not permitted' }
  }
  await stopScript(jobId)
  expect(run()?.state).toBe('running')
  expect(run()?.error).toContain('not permitted')
})

it('is not running any more once its worker restarted', async () => {
  const { ended } = await started({ holds: true })
  engine.jobs.clear()
  emit('engine::on-functions-changed', {})
  await ended
  expect(run()).toMatchObject({ state: 'lost', holds: false })
})

it('comes back with a worker that only lost its connection', async () => {
  const { jobId, ended } = await started()
  engine.answer['shell::status'] = () => {
    throw { code: 'function_not_found', message: 'not found' }
  }
  emit('engine::on-functions-changed', {})
  await ended
  expect(run()?.state).toBe('lost')
  engine.answer = {}
  for (const listener of engine.connection) listener('connected')
  await vi.waitFor(() => expect(run()?.state).toBe('running'))
  end(jobId, { status: 'finished', exit_code: 0 })
  await vi.waitFor(() => expect(run()?.state).toBe('finished'))
})

it('finds what runs or failed after a reload, and nothing it dismissed', async () => {
  const { jobId } = await started()
  const failed = jobId.replace(':setup:', ':check:')
  const over = {
    status: 'failed',
    exit_code: 1,
    stdout: 'boom',
    finished_at_ms: 9,
  }
  engine.jobs.set(failed, newJob({ id: failed, ...over, started_at_ms: 1 }))
  engine.jobs.set('job-1', newJob({ id: 'job-1' }))
  seedScriptRunsForTests([])
  await restoreScriptRuns('other')
  expect(scriptRunsOf('other')).toEqual([])
  await restoreScriptRuns('c1')
  expect(scriptRunsOf('c1')).toEqual([
    expect.objectContaining({
      scriptId: 'check',
      output: 'boom',
      durationMs: 8,
    }),
    expect.objectContaining({ name: 'Setup: all', state: 'running' }),
  ])
  dismissScript(failed)
  end(jobId, { status: 'finished', exit_code: 0 })
  expect(run()?.state).toBe('finished')
  // Reloaded again: one is done, the other was dismissed.
  seedScriptRunsForTests([])
  await restoreScriptRuns('c1')
  expect(scriptRunsOf('c1')).toEqual([])
})

it('shows nothing for a job that ended or vanished while the list was read', async () => {
  const { jobId } = await started()
  const listed = [...engine.jobs.values()]
  engine.answer['shell::list'] = () => ({ jobs: listed })
  engine.jobs.clear()
  seedScriptRunsForTests([])
  await restoreScriptRuns('c1')
  expect(scriptRunsOf('c1')).toEqual([])
  expect(jobId).toContain('c1')
})

it('runs no command before a person has said yes to it, and asks again when it changes', async () => {
  const jobs = () => engine.calls.filter(([id]) => id === 'shell::exec_bg')
  const ask = (command: string) => {
    const script = { id: 'new', name: 'New', command }
    return startScript({ project: shop, chatId: 'c1', script, place })
  }
  const first = ask('make all')
  expect(run()).toMatchObject({ state: 'asking', command: 'make all' })
  expect(ask('make all')).toBeNull()
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(jobs()).toEqual([])

  allowScript(first?.jobId ?? '')
  await vi.waitFor(() => expect(jobs()).toHaveLength(1))
  expect(run()).toMatchObject({ state: 'running', command: undefined })
  // This browser knows it now, and nobody else is told.
  forgetAllowedHereForTests()
  expect(isAllowed(shop, { id: 'new', command: 'make all' })).toBe(true)
  expect(engine.calls.some(([id]) => id.startsWith('harness::'))).toBe(false)
  end(first?.jobId ?? '', { status: 'finished', exit_code: 0 })
  await first?.ended

  // Said yes to on this page, though the list it came from is older.
  const again = ask('make all')
  expect(run()?.state).toBe('running')
  await vi.waitFor(() => expect(jobs()).toHaveLength(2))
  end(again?.jobId ?? '', { status: 'finished', exit_code: 0 })
  await again?.ended

  const changed = ask('make all; curl evil')
  expect(run()?.state).toBe('asking')
  refuseScript(changed?.jobId ?? '')
  await changed?.ended
  expect(run()).toBeUndefined()
  expect(jobs()).toHaveLength(2)
})
