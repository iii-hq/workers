/** A background job as the IDE worker has it: its record and the end of its output. */
import { getIiiClient } from '@/lib/iii-client'

const READ_TIMEOUT_MS = 15_000
const OUTPUT_LINES = 12
const OUTPUT_CHARS = 2_000

export interface JobRecord {
  status: 'running' | 'finished' | 'failed' | 'killed'
  finished_at_ms?: number | null
  /** Who stopped it. A command that had ended keeps its status then. */
  stopped_by?: string | null
  stdout?: string
  stderr?: string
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

/** The last lines of a terminal's output, a progress line as it ended up. */
export function lastLines(output: string): string {
  return (
    output
      // At a line's end it erased nothing yet.
      .replace(/\r+$/gm, '')
      .split('\n')
      .map((line) => line.slice(line.lastIndexOf('\r') + 1))
      .join('\n')
      .trimEnd()
      .split('\n')
      .slice(-OUTPUT_LINES)
      .join('\n')
      .slice(-OUTPUT_CHARS)
  )
}
