/**
 * Work that grows with how much it knows, a slice at a time. The host stops an
 * app whose step takes 250 ms, whatever the phone: so a step does one slice,
 * of whoever asked, and what the person waits for goes before the rest.
 */

interface Job {
  /** Does a part of it; whether there is more. */
  slice: () => boolean
  waited: boolean
}
let jobs: readonly Job[] = []
/** The next step has one of them to do. */
let going = false

const later = (): void => {
  if (going || !jobs.length) return
  going = true
  setTimeout(run, 0)
}
const run = (): void => {
  going = false
  const job = jobs.find((j) => j.waited) ?? jobs[0]
  let more = false
  try {
    more = job?.slice() ?? false
  } finally {
    if (!more) jobs = jobs.filter((j) => j !== job)
    later()
  }
}

/** Runs `slice` once a step until it says there is no more, or it is dropped with what this returns; `waited`: the person waits for it. */
export function everyStep(slice: () => boolean, waited = false): () => void {
  const job: Job = { slice, waited }
  jobs = [...jobs, job]
  later()
  return () => {
    jobs = jobs.filter((j) => j !== job)
  }
}

/** The same with a generator: `on` gets what it stops with, and what it ends with. */
export const bySlices = <P, R>(work: Generator<P, R>, on: (part: P | R, done: boolean) => void, waited = false) =>
  everyStep(() => {
    const { value, done = false } = work.next()
    on(value, done)
    return !done
  }, waited)

/** The next step: what came before it is drawn apart from what is done with it. */
export const nextStep = (): Promise<void> => new Promise((go) => setTimeout(go, 0))
