/**
 * A project script's job as the IDE worker has it: its id, which names the
 * chat and the script, its record and the end of its output.
 */
import { errorCode } from '@iii-dev/console-ui/format'
import { getIiiClient } from '@/lib/iii-client'

const JOB_PREFIX = 'project-script'
/** The IDE worker's code for a job it has no record of. */
const NO_SUCH_JOB = 'S211'
export const READ_TIMEOUT_MS = 15_000
const OUTPUT_LINES = 12
const OUTPUT_CHARS = 2_000
const DISMISSED_KEY = 'iii-dismissed-scripts'
const DISMISSED_MAX = 50

export interface JobRecord {
  status: 'running' | 'finished' | 'failed' | 'killed'
  exit_code?: number | null
  started_at_ms: number
  finished_at_ms?: number | null
  stdout?: string
  stderr?: string
  stdout_truncated?: boolean
}

/** `project-script:<chat>:<script>:<name>:<run>`, each part encoded. The IDE
    worker reads the chat from it (its README, "Background job completion"). */
export function jobIdFor(
  chatId: string,
  script: { id: string; name: string },
): string {
  return [JOB_PREFIX, chatId, script.id, script.name, crypto.randomUUID()]
    .map(encodeURIComponent)
    .join(':')
}

/** Null for every other job, and for one that names no chat. */
export function parseJobId(
  jobId: string,
): { jobId: string; chatId: string; scriptId: string; name: string } | null {
  const parts = jobId.split(':')
  if (parts.length !== 5 || parts[0] !== JOB_PREFIX) return null
  try {
    const [, chatId = '', scriptId = '', name = ''] =
      parts.map(decodeURIComponent)
    if (!chatId || chatId.trim() !== chatId || /\p{Cc}/u.test(chatId))
      return null
    return { jobId, chatId, scriptId, name }
  } catch {
    return null
  }
}

export async function readJob(jobId: string): Promise<JobRecord> {
  const client = await getIiiClient()
  const { job } = await client.call<{ job: JobRecord }>(
    'shell::status',
    { job_id: jobId },
    { timeoutMs: READ_TIMEOUT_MS },
  )
  return job
}

/** The worker has no record of the job: it restarted, or it ended long ago. */
export function isForgotten(err: unknown): boolean {
  return errorCode(err) === NO_SUCH_JOB
}

/** The last lines of a terminal's output, a progress line as it ended up. */
export function lastLines(output: string): string {
  return output
    .replace(/\r+\n/g, '\n')
    .split('\n')
    .map((line) => line.slice(line.lastIndexOf('\r') + 1))
    .join('\n')
    .trimEnd()
    .split('\n')
    .slice(-OUTPUT_LINES)
    .join('\n')
    .slice(-OUTPUT_CHARS)
}

/** The ended jobs the person took off the screen, in this browser. */
export function dismissedJobs(): string[] {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(DISMISSED_KEY) ?? '[]')
    return Array.isArray(raw) ? raw.map(String) : []
  } catch {
    return []
  }
}

export function rememberDismissed(jobId: string): void {
  try {
    localStorage.setItem(
      DISMISSED_KEY,
      JSON.stringify([...dismissedJobs(), jobId].slice(-DISMISSED_MAX)),
    )
  } catch {
    // It comes back with a reload.
  }
}
