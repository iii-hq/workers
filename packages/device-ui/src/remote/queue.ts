import type { Phase } from './api'

type Job = { move?: [number, number]; run: () => Promise<unknown> }

/**
 * Input for one device, one call after the other, so that a finger can't lift
 * before its last move. Moves that wait give way to the newest one.
 */
export function createQueue(
  touch: (phase: Phase, x: number, y: number) => Promise<unknown>,
  failed: (error: unknown) => void,
) {
  const jobs: Job[] = []
  let busy = false

  const work = async () => {
    if (busy) return
    busy = true
    for (let job = jobs.shift(); job; job = jobs.shift()) {
      try {
        await (job.move ? touch('move', ...job.move) : job.run())
      } catch (error) {
        failed(error)
      }
    }
    busy = false
  }

  return {
    touch(phase: Phase, x: number, y: number) {
      const last = jobs[jobs.length - 1]
      if (phase === 'move' && last?.move) last.move = [x, y]
      else jobs.push({ move: phase === 'move' ? [x, y] : undefined, run: () => touch(phase, x, y) })
      void work()
    },
    run(run: () => Promise<unknown>) {
      jobs.push({ run })
      void work()
    },
  }
}

export type Queue = ReturnType<typeof createQueue>
