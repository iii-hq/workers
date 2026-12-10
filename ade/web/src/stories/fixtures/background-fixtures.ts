import { useEffect, useMemo, useRef, useState } from 'react'
import type {
  BackgroundItem,
  MonitorEvent,
  ShellRead,
} from '@/components/chat/background/background-items'

/* The Acme demo's background work (acp-agents §3, §4): a dev server, a
   watched test run, a deploy log, and the ones that ended. Demo data only. */

const SECOND = 1000
const MINUTE = 60 * SECOND

export function backgroundItems(now: number) {
  const dev: BackgroundItem = {
    id: 'bpn6s5zzb',
    kind: 'shell',
    n: 1,
    toolCallId: 'toolu_01AcmeDev',
    command: 'npm run dev',
    description: 'Start the dev server',
    state: 'running',
    startedAtMs: now - 4 * MINUTE - 12 * SECOND,
    deadlineMs: now + 26 * MINUTE,
    lastLine: 'POST /webhooks/deliver 202 38 ms',
    bytes: DEV_OUTPUT.length,
  }
  const tests: BackgroundItem = {
    id: 'b7c1qk2x0',
    kind: 'shell',
    n: 2,
    toolCallId: 'toolu_01AcmeTests',
    command: 'npm test -- --watch retry',
    description: 'Watch the retry tests',
    state: 'running',
    startedAtMs: now - 2 * MINUTE - 40 * SECOND,
    lastLine: 'Tests: 18 passed, 18 total',
    bytes: 2_310,
  }
  const deploy: BackgroundItem = {
    id: 'mz8d0v4rt',
    kind: 'monitor',
    n: 1,
    toolCallId: 'toolu_01AcmeDeploy',
    command: 'kubectl logs -f deploy/api',
    description: 'Watch the deploy logs',
    state: 'running',
    startedAtMs: now - 3 * MINUTE - 5 * SECOND,
    deadlineMs: now + 2 * MINUTE,
    lastLine: 'rollout 2/3 healthy',
    bytes: 1_184,
    eventCount: DEPLOY_EVENTS.length,
  }
  const build: BackgroundItem = {
    id: 'b3hk9w1me',
    kind: 'shell',
    n: 3,
    toolCallId: 'toolu_01AcmeBuild',
    command: 'docker build -t acme/api:1.4.0 .',
    description: 'Build the API image',
    state: 'exited',
    exitCode: 1,
    startedAtMs: now - 3 * MINUTE,
    endedAtMs: now - 20 * SECOND,
    lastLine: 'ERROR: failed to solve: npm ci exited 1',
    bytes: 6_020,
  }
  const lint: BackgroundItem = {
    id: 'b0n2c8tfa',
    kind: 'shell',
    n: 4,
    toolCallId: 'toolu_01AcmeLint',
    command: 'npm run lint',
    state: 'exited',
    exitCode: 0,
    startedAtMs: now - 70 * SECOND,
    endedAtMs: now - 12 * SECOND,
    lastLine: '✔ 214 files linted',
    bytes: 890,
  }
  const tail: BackgroundItem = {
    id: 'b5r7ya3uq',
    kind: 'shell',
    n: 5,
    toolCallId: 'toolu_01AcmeTail',
    command: 'tail -f logs/worker.log',
    description: 'Follow the worker log',
    state: 'stopped',
    startedAtMs: now - 9 * MINUTE,
    endedAtMs: now - 30 * SECOND,
    lastLine: 'job 4411 done in 1.2 s',
    bytes: 14_400,
  }
  const queue: BackgroundItem = {
    id: 'mq4e6s1pd',
    kind: 'monitor',
    n: 2,
    toolCallId: 'toolu_01AcmeQueue',
    command: 'node scripts/queue-depth.js --every 5s',
    description: 'Watch the queue depth',
    state: 'lost',
    startedAtMs: now - 6 * MINUTE,
    lastLine: 'depth 12',
    bytes: 420,
    eventCount: 41,
  }
  return { dev, tests, deploy, build, lint, tail, queue }
}

export const DEV_OUTPUT = [
  '\u001b[1m> acme-api@1.4.0 dev\u001b[0m',
  '> tsx watch src/server.ts',
  '',
  '\u001b[32m✔\u001b[0m loaded .env.development',
  '\u001b[36minfo\u001b[0m  listening on http://localhost:3000',
  'GET  /health 200 2 ms',
  'POST /webhooks/deliver 202 41 ms',
  '\u001b[33mwarn\u001b[0m  retry 1/5 for delivery d_8821 in 2 s',
  'POST /webhooks/deliver 202 36 ms',
  'GET  /deliveries?status=failed 200 9 ms',
  'POST /webhooks/deliver 202 38 ms',
  '',
].join('\n')

/** Lines a running dev server keeps printing, for the live story. */
export const DEV_MORE = [
  'GET  /health 200 1 ms',
  'POST /webhooks/deliver 202 35 ms',
  '\u001b[33mwarn\u001b[0m  retry 2/5 for delivery d_8821 in 4 s',
  'POST /webhooks/deliver 202 40 ms',
  'GET  /deliveries/d_8821 200 6 ms',
  'POST /webhooks/deliver 202 37 ms',
]

const DEPLOY_LINES: Array<[string, boolean?]> = [
  ['deployment "api" image updated to acme/api:1.4.0'],
  ['pod api-7c9f-x2v1: pulling image'],
  ['pod api-7c9f-x2v1: started'],
  ['readiness probe failed: GET /health 503', true],
  ['pod api-7c9f-x2v1: ready'],
  ['rollout 1/3 healthy'],
  ['pod api-7c9f-k8q4: started'],
  ['pod api-7c9f-k8q4: ready'],
  ['rollout 2/3 healthy'],
]

export function deployEvents(now: number): MonitorEvent[] {
  const start = now - 3 * MINUTE
  return DEPLOY_LINES.map(([line, stderr], i) => ({
    seq: i + 1,
    atMs: start + i * 17 * SECOND,
    line,
    ...(stderr ? { stderr } : {}),
  }))
}
const DEPLOY_EVENTS = DEPLOY_LINES

/** A shell read over a fixed text, sliced as acp-client slices its file. */
export function readFrom(text: string) {
  return async (_id: string, after?: number): Promise<ShellRead> => {
    const from = after ?? 0
    return {
      from,
      next: text.length,
      text: text.slice(from),
      more: false,
      truncated: false,
    }
  }
}

/**
 * A dev server still printing: its item's `bytes` grows by a line every
 * `everyMs`, and its read slices the text so far, like a live shell.
 */
export function useLiveShell(item: BackgroundItem, everyMs = 1500) {
  const [printed, setPrinted] = useState(0)
  useEffect(() => {
    const timer = window.setInterval(
      () => setPrinted((count) => count + 1),
      everyMs,
    )
    return () => window.clearInterval(timer)
  }, [everyMs])
  const text = useMemo(() => {
    const extra = Array.from(
      { length: printed },
      (_, i) => DEV_MORE[i % DEV_MORE.length],
    )
    return DEV_OUTPUT + (extra.length ? `${extra.join('\n')}\n` : '')
  }, [printed])
  const textRef = useRef(text)
  textRef.current = text
  const readShell = useMemo(
    () => async (_id: string, after?: number) =>
      readFrom(textRef.current)(_id, after),
    [],
  )
  const live = useMemo(
    () => ({
      ...item,
      bytes: text.length,
      lastLine: text.trimEnd().split('\n').at(-1),
    }),
    [item, text],
  )
  return { item: live, readShell }
}
