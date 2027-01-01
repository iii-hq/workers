import { app, cron, runs } from '../../../../cron/native-ui/test/fake'
import type { Sim, Stage } from '../stage'

export async function start(): Promise<Sim> {
  const w = cron()
  const host = await app(w)
  const stage = host as unknown as Stage
  let n = 0
  const run = (status: 'done' | 'failed') => async () => {
    n += 1
    const id = `web${n}`.padEnd(32, '0')
    const at = stage.clock
    const base = { id, at, started_at: at, trigger: 'fire' }
    await runs(host, w, 'inventory', { ...base, status: 'running' })
    setTimeout(
      () =>
        runs(host, w, 'inventory', {
          ...base,
          status,
          ended_at: stage.clock,
          took_ms: 1400,
          ...(status === 'failed' ? { error: 'warehouse-api sent no reply' } : {}),
        }),
      1400,
    )
  }
  return {
    stage,
    acts: [
      { label: 'Fire a schedule', run: run('done') },
      { label: 'Make one fail', run: run('failed') },
    ],
  }
}
