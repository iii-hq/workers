/**
 * The stack the cold start test opens: a real engine, the real `ade` binary,
 * the made-up workers of `cold-start-fixture.ts`, and a proxy in front of the
 * ADE that records every file the browser asks for.
 *
 * Counting in the proxy and not in the browser is the point: a file the
 * browser or its service worker already has never reaches the server, a file
 * it only rechecks does, and the bytes are the ones on the wire.
 */

import { type ChildProcess, spawn } from 'node:child_process'
import { openSync, readFileSync, rmSync } from 'node:fs'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import http from 'node:http'
import net from 'node:net'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { stripVTControlCharacters } from 'node:util'
import { registerWorker } from 'iii-browser-sdk'
import { registerWorker as registerProcess } from 'iii-sdk'
import { fromJSONSchema } from 'zod'
import { coldStartAssets } from './cold-start-fixture'

/**
 * Added by the test to every file, as a console on another machine would add.
 * Without it a file asked for after another one finished costs almost nothing
 * here, and files loaded side by side look as if they had waited in turn.
 */
export const LATENCY_MS = Number.parseInt(
  process.env.COLD_START_LATENCY_MS ?? '20',
  10,
)

export interface ServedFile {
  path: string
  status: number
  /** Response head and body, as the ADE sent them. */
  bytes: number
  start: number
  end: number
}

export interface ColdStartStack {
  url: string
  /** The ADE itself, without the recording proxy in front. */
  adePort: number
  /** Removed with the stack: browser profiles go here. */
  dir: string
  /** What was served since the last call. */
  take(): ServedFile[]
  /** Resolves once no file was in flight for `quietMs`. */
  idle(quietMs?: number): Promise<void>
  stop(): Promise<void>
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

async function until(what: string, check: () => Promise<boolean>) {
  const deadline = Date.now() + 20_000
  while (Date.now() < deadline) {
    if (await check().catch(() => false)) return
    await sleep(100)
  }
  throw new Error(`timed out waiting for ${what}`)
}

export async function listen(server: net.Server): Promise<number> {
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject)
    server.listen(0, '127.0.0.1', resolve)
  })
  return (server.address() as net.AddressInfo).port
}

async function freePort(): Promise<number> {
  const server = net.createServer()
  const port = await listen(server)
  await new Promise((resolve) => server.close(resolve))
  return port
}

function recordingProxy(adePort: number) {
  let served: ServedFile[] = []
  let inFlight = 0
  let lastChange = Date.now()
  const sockets = new Set<net.Socket>()
  const agent = new http.Agent({ keepAlive: true })

  const server = http.createServer(async (request, response) => {
    const file: ServedFile = {
      path: new URL(request.url ?? '/', 'http://ade').pathname,
      status: 0,
      bytes: 0,
      start: performance.now(),
      end: 0,
    }
    inFlight++
    lastChange = Date.now()
    response.once('close', () => {
      file.end = performance.now()
      served.push(file)
      inFlight--
      lastChange = Date.now()
    })
    await sleep(LATENCY_MS)
    const upstream = http.request(
      {
        host: '127.0.0.1',
        port: adePort,
        method: request.method,
        path: request.url,
        headers: request.headers,
        agent,
      },
      (answer) => {
        file.status = answer.statusCode ?? 0
        // Status line, headers (`: ` or CRLF after each part), empty line.
        file.bytes =
          `HTTP/1.1 ${file.status} ${answer.statusMessage}`.length + 4
        for (const part of answer.rawHeaders) file.bytes += part.length + 2
        response.writeHead(file.status, answer.rawHeaders)
        answer.on('data', (chunk: Buffer) => {
          file.bytes += chunk.length
        })
        answer.pipe(response)
      },
    )
    upstream.on('error', () => response.destroy())
    request.pipe(upstream)
  })

  // The engine socket passes through untouched.
  server.on('upgrade', (request, socket, head) => {
    const upstream = net.connect(adePort, '127.0.0.1', () => {
      const lines = [`${request.method} ${request.url} HTTP/1.1`]
      for (let i = 0; i < request.rawHeaders.length; i += 2) {
        lines.push(`${request.rawHeaders[i]}: ${request.rawHeaders[i + 1]}`)
      }
      upstream.write(`${lines.join('\r\n')}\r\n\r\n`)
      upstream.write(head)
      upstream.pipe(socket).pipe(upstream)
    })
    upstream.on('error', () => socket.destroy())
    socket.on('error', () => upstream.destroy())
  })
  server.on('connection', (socket) => {
    sockets.add(socket)
    socket.once('close', () => sockets.delete(socket))
  })

  return {
    server,
    take() {
      const files = served
      served = []
      return files
    },
    async idle(quietMs = 750) {
      await until('the console to stop asking for files', async () => {
        return inFlight === 0 && Date.now() - lastChange >= quietMs
      })
    },
    close() {
      agent.destroy()
      for (const socket of sockets) socket.destroy()
      server.close()
    },
  }
}

/**
 * `answer`, if the real session-manager could give it: the file is the
 * contract its own tests hold it to.
 */
function asSessionManager<T>(functionId: string, answer: T): T {
  const file = path.join(
    import.meta.dirname,
    '../../../../session-manager/tests/golden/schemas',
    `${functionId.replace('::', '.')}.json`,
  )
  const { response_schema } = JSON.parse(readFileSync(file, 'utf8'))
  fromJSONSchema(response_schema).parse(answer)
  return answer
}

/**
 * A question with an editor's selection, a call with its result, a reply that
 * was stopped, and the answer. PRIVATE marks what no browser may keep.
 */
function madeUpChat(title: string) {
  const text = (words: string) => [{ type: 'text', text: words }]
  const reply = {
    role: 'assistant',
    model: 'made-up',
    provider: 'made-up',
  }
  return [
    {
      entry_id: 'question',
      message: {
        role: 'user',
        content: text(
          `What grows in ${title}?\n<ide_selection>PRIVATE</ide_selection>`,
        ),
        timestamp: 1,
      },
    },
    {
      entry_id: 'call',
      message: {
        ...reply,
        stop_reason: 'function_call',
        content: [
          {
            type: 'function_call',
            id: 'call-1',
            function_id: 'shell::exec',
            arguments: { command: `cat PRIVATE-${title}` },
          },
        ],
        timestamp: 2,
      },
    },
    {
      entry_id: 'result',
      message: {
        role: 'function_result',
        function_call_id: 'call-1',
        function_id: 'shell::exec',
        content: text(`PRIVATE result of ${title}`),
        timestamp: 3,
      },
    },
    {
      entry_id: 'stopped',
      message: {
        ...reply,
        stop_reason: 'aborted',
        content: text(`PRIVATE half of a reply about ${title}`),
        timestamp: 4,
      },
    },
    {
      entry_id: 'answer',
      message: {
        ...reply,
        stop_reason: 'end',
        content: text(
          `Tomatoes grow in ${title}.\n\n\`\`\`sh\nTOKEN=PRIVATE-0 water\n\`\`\``,
        ),
        timestamp: 5,
      },
    },
  ]
}

export async function startColdStartStack(options: {
  engineBin: string
  adeBin: string
  logDir: string
  /**
   * Titles of made-up chats, served by a made-up session-manager in place of
   * the worker page files.
   */
  chats?: string[]
}): Promise<ColdStartStack> {
  await mkdir(options.logDir, { recursive: true })
  const enginePort = await freePort()
  const adePort = await freePort()
  // Last: from here on `abandon` and `stop` clean up.
  const dir = await mkdtemp(path.join(tmpdir(), 'ade-cold-start-'))
  const engineUrl = `ws://127.0.0.1:${enginePort}`
  const children: ChildProcess[] = []
  const closers: (() => unknown)[] = []

  // A timed-out or interrupted run never reaches `stop`.
  const abandon = () => {
    for (const child of children) child.kill('SIGKILL')
    rmSync(dir, { recursive: true, force: true, maxRetries: 5 })
  }
  process.once('exit', abandon)

  const start = async (name: string, bin: string, args: string[]) => {
    const log = openSync(path.join(options.logDir, `${name}.log`), 'w')
    const child = spawn(bin, args, {
      cwd: dir,
      env: {
        PATH: process.env.PATH,
        // Neither process may read or write the developer's own ~/.iii.
        HOME: dir,
        III_COMPOSE_DIR: dir,
        III_TELEMETRY_ENABLED: 'false',
        III_CONSOLE_ONBOARDING_AUTO_OPEN: 'false',
      },
      stdio: ['ignore', log, log],
    })
    // A binary that is not there is an `error` event, not an exit.
    await new Promise((resolve, reject) => {
      child.once('spawn', resolve)
      child.once('error', reject)
    })
    children.push(child)
  }

  /**
   * Wait for our own process to say that it has its port. Another program may
   * take the port between `freePort` and the start: an engine then keeps
   * running without it, and whoever answers there is not ours to write to.
   */
  const listening = async (name: string, line: string) => {
    const log = path.join(options.logDir, `${name}.log`)
    await until(`"${line}" in ${log}`, async () =>
      stripVTControlCharacters(await readFile(log, 'utf8')).includes(line),
    )
  }

  const stop = async () => {
    for (const close of closers.reverse()) await close()
    await Promise.all(
      children.map(async (child) => {
        if (child.exitCode !== null || child.signalCode !== null) return
        const exited = new Promise((resolve) => child.once('exit', resolve))
        child.kill('SIGTERM')
        const timer = setTimeout(() => child.kill('SIGKILL'), 3_000)
        await exited
        clearTimeout(timer)
      }),
    )
    await rm(dir, { recursive: true, force: true, maxRetries: 5 })
    process.off('exit', abandon)
  }

  try {
    await writeFile(
      path.join(dir, 'engine.yaml'),
      `workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: ${enginePort}\n  - name: configuration\n    config:\n      adapter:\n        name: fs\n        config:\n          directory: ${dir}/configuration\n`,
    )
    await writeFile(
      path.join(dir, 'ade.yaml'),
      `http_port: ${adePort}\nhttp_host: 127.0.0.1\ndata_dir: ${dir}/ade\n`,
    )
    await start('engine', options.engineBin, [
      '--config',
      path.join(dir, 'engine.yaml'),
      '--no-update-check',
    ])
    await listening('engine', `listening on address: 127.0.0.1:${enginePort}`)
    await start('ade', options.adeBin, [
      '--url',
      engineUrl,
      '--config',
      path.join(dir, 'ade.yaml'),
    ])
    await listening('ade', `ade http listening addr=127.0.0.1:${adePort}`)

    const assets = options.chats ? [] : coldStartAssets()
    const byPath = new Map(assets.map((asset) => [asset.path, asset]))
    const worker = registerWorker(engineUrl)
    closers.push(() => worker.shutdown())
    worker.registerFunction(
      'cold-start::ui-content',
      async ({ path: name }: { path: string }) => {
        const asset = byPath.get(name)
        if (!asset) throw new Error(`unknown ui asset: ${name}`)
        return { content: asset.content }
      },
    )
    for (const { kind, path: name } of assets) {
      worker.observe(
        { function_id: 'ade::ui::asset', args: { kind, path: name } },
        'cold-start::ui-content',
      )
    }
    if (options.chats) {
      const now = Date.now()
      const sessions = options.chats.map((title, n) => ({
        session_id: title.toLowerCase().replaceAll(' ', '-'),
        title,
        description: '',
        status: 'idle',
        created_at: now - n * 60_000,
        updated_at: now - n * 60_000,
        message_count: 5,
      }))
      // As a process: the engine lists no worker without a pid, and the
      // console asks for chats only where it finds this one in the list.
      const manager = registerProcess(engineUrl, {
        workerName: 'session-manager',
      })
      closers.push(() => manager.shutdown())
      const list = asSessionManager('session::list', { sessions })
      manager.registerFunction('session::list', async () => list)
      manager.registerFunction(
        'session::messages-tail',
        async ({ session_id }: { session_id: string }) => {
          const title = sessions.find(
            (session) => session.session_id === session_id,
          )?.title
          return asSessionManager('session::messages-tail', {
            messages: title ? madeUpChat(title) : [],
            has_more: false,
          })
        },
      )
      await until('the made-up session-manager to be listed', async () => {
        const listed = await manager.call<
          unknown,
          { workers: { name: string }[] }
        >({
          function_id: 'engine::workers::list',
          payload: {},
        })
        return listed.workers.some(({ name }) => name === 'session-manager')
      })
    }
    let count = 0
    await until('every worker page file to be served', async () => {
      const response = await fetch(`http://127.0.0.1:${adePort}/ui`, {
        signal: AbortSignal.timeout(5_000),
      })
      const manifest = (await response.json()) as { assets: { path: string }[] }
      const served = new Set(manifest.assets.map((asset) => asset.path))
      // The ADE and the engine add files of their own: wait for those too.
      const settled = served.size === count
      count = served.size
      if (!settled) await sleep(400)
      return settled && assets.every((asset) => served.has(asset.path))
    })

    const proxy = recordingProxy(adePort)
    const port = await listen(proxy.server)
    closers.push(() => proxy.close())
    return {
      url: `http://127.0.0.1:${port}/`,
      adePort,
      dir,
      take: proxy.take,
      idle: proxy.idle,
      stop,
    }
  } catch (error) {
    await stop()
    throw error
  }
}
