/** What the ADE worker says on `/runtime`, with the answer's status. */
export interface RuntimeAnswer {
  ok: boolean
  status: number
  value: Record<string, unknown>
}

let asking: Promise<RuntimeAnswer> | null = null

/**
 * Ask `/runtime`. The client, telemetry and the engine picker all do so as the
 * page opens: while one request is out, they share it. The next one asks anew,
 * so nobody gets an answer from before a reconnect.
 */
export function fetchRuntime(): Promise<RuntimeAnswer> {
  if (asking) return asking
  const mine = ask().finally(() => {
    if (asking === mine) asking = null
  })
  asking = mine
  return mine
}

async function ask(): Promise<RuntimeAnswer> {
  const response = await fetch(new URL('./runtime', window.location.href), {
    cache: 'no-store',
    signal: AbortSignal.timeout(10_000),
  })
  const { ok, status } = response
  return { ok, status, value: ok ? await response.json() : {} }
}
