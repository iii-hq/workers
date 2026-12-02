import { execFile, spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { homedir, hostname, tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { type AcpTurnResult, runAcpTurn } from './acp.ts'
import type { AgentModel, AgentProbe, Antigravity, ErrorKind, TurnResult } from './types.ts'

export const DEFAULT_MODEL = 'default'
/** The official installer (macOS and Linux); it puts agy in ~/.local/bin. */
export const INSTALL_COMMAND = 'curl -fsSL https://antigravity.google/cli/install.sh | bash'
const MODELS_TIMEOUT_MS = 30_000
const VERSION_TIMEOUT_MS = 5_000
const execFileAsync = promisify(execFile)

const DENY_DECISION = JSON.stringify({
  decision: 'deny',
  reason: 'Blocked: the host runs iii functions itself; your own tools are disabled.',
})

/**
 * Workspace hook that blocks every agy tool call before it runs, in ACP as in print mode. It also
 * blocks the `iii` stub tools: those calls are taken from the ACP stream and run by the caller.
 */
export const HOOKS_JSON = JSON.stringify({
  'provider-antigravity-deny-all': {
    PreToolUse: [
      {
        matcher: '*',
        hooks: [
          {
            type: 'command',
            command: `cat >/dev/null; printf '%s' '${DENY_DECISION}'`,
            timeout: 5,
          },
        ],
      },
    ],
  },
})

const ICON_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 2 2 21h4.2L12 9.6 17.8 21H22L12 2Zm0 11.2L9.4 18.4h5.2L12 13.2Z"/></svg>'

/**
 * Env vars agy needs: locale and temp, the keyring (Secret Service over D-Bus on Linux), and the
 * sign-in modes the Antigravity docs list (API key, ADC). III_* and other worker secrets stay out.
 */
const ENV_ALLOWLIST = [
  'HOME',
  'PATH',
  'USER',
  'LOGNAME',
  'LANG',
  'LC_ALL',
  'LC_CTYPE',
  'TERM',
  'TMPDIR',
  'SHELL',
  'XDG_CONFIG_HOME',
  'XDG_CACHE_HOME',
  'XDG_DATA_HOME',
  'XDG_RUNTIME_DIR',
  'DBUS_SESSION_BUS_ADDRESS',
  'GEMINI_API_KEY',
  'GOOGLE_GEMINI_BASE_URL',
  'AGY_ADC_AUTH',
  'GOOGLE_CLOUD_PROJECT',
  'GOOGLE_CLOUD_LOCATION',
  'GOOGLE_CLOUD_QUOTA_PROJECT',
  'GOOGLE_APPLICATION_CREDENTIALS',
]

/** The agy binary and where it came from: the saved setting wins over AGY_BIN, then the usual places. */
export function resolveAgyBinary(
  configured = '',
  env: NodeJS.ProcessEnv = process.env,
): Pick<AgentProbe['binary'], 'path' | 'source'> {
  if (configured.trim()) return { path: configured.trim(), source: 'setting' }
  const fromEnv = env.AGY_BIN?.trim()
  if (fromEnv) return { path: fromEnv, source: 'env' }
  const local = join(homedir(), '.local', 'bin', 'agy')
  return existsSync(local) ? { path: local, source: 'home' } : { path: 'agy', source: 'path' }
}

/** A binary that cannot start: missing, not executable, a directory. */
function binaryError(error: NodeJS.ErrnoException, bin: string): string {
  return `agy binary ${error.code === 'ENOENT' ? 'not found' : `not usable: ${error.code}`} (${bin})`
}

/** What a chat user reads when agy cannot start: what is wrong, on which machine, and the fix. */
function setupError(error: NodeJS.ErrnoException, bin: string): string {
  if (error.code !== 'ENOENT')
    return `${binaryError(error, bin)} on ${hostname()}; set the agy path in Settings > Antigravity or AGY_BIN`
  return (
    `The Antigravity CLI is not installed on ${hostname()} (${binaryError(error, bin)}). ` +
    `Install it there with \`${INSTALL_COMMAND}\`, or set the agy path in Settings > Antigravity.`
  )
}

/** What a chat user reads when agy is signed out: the command that fixes it, on which machine. */
function signedOutError(bin: string, detail: string): string {
  return `The Antigravity CLI is not signed in on ${hostname()}. Run \`${loginCommand(bin)}\` in a terminal there, then try again. (agy: ${detail.trim()})`
}

/** The sign-in command as the user pastes it into a shell. */
function loginCommand(bin: string): string {
  return `${shellWord(bin)} acp --login`
}

function shellWord(word: string): string {
  return /^[\w./-]+$/.test(word) ? word : `'${word.replaceAll("'", `'\\''`)}'`
}

/** Only `modelProvider` of agy's settings.json is looked at; a missing or broken file reads as unset. */
async function modelProvider(dataDir: string): Promise<unknown> {
  try {
    return JSON.parse(await readFile(join(dataDir, 'settings.json'), 'utf8'))?.modelProvider
  } catch {
    return undefined
  }
}

export function childEnv(env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const out: NodeJS.ProcessEnv = {}
  for (const key of ENV_ALLOWLIST) if (env[key] !== undefined) out[key] = env[key]
  return out
}

/** `agy models` prints `id<TAB>label` rows after a "Fetching..." line. */
export function parseModelList(stdout: string): AgentModel[] {
  const seen = new Set<string>()
  return stdout.split('\n').flatMap((line) => {
    const [id, label] = line.split('\t').map((part) => part.trim())
    if (!id || !label || seen.has(id)) return []
    seen.add(id)
    return [{ id, label }]
  })
}

const EFFORTS = ['low', 'medium', 'high', 'xhigh']

/**
 * agy lists one id per model and effort (`gemini-4-neon-high`). Folds them into one model per
 * family with its efforts, the way agy's own model switcher shows them.
 */
export function groupModels(rows: AgentModel[]): AgentModel[] {
  const families = new Map<string, AgentModel & { efforts: string[] }>()
  for (const row of rows) {
    const match = /^(.+)-(low|medium|high|xhigh)$/.exec(row.id)
    const id = match ? match[1] : row.id
    const family = families.get(id) ?? {
      id,
      label: row.label.replace(/\s*\((low|medium|high|xhigh)\)\s*$/i, ''),
      efforts: [],
    }
    if (match) family.efforts.push(match[2])
    families.set(id, family)
  }
  return [...families.values()].map((family) => ({
    id: family.id,
    label: family.label,
    ...(family.efforts.length > 0 ? { efforts: EFFORTS.filter((effort) => family.efforts.includes(effort)) } : {}),
    vision: hasVision(family.id),
    contextWindow: contextWindow(family.id),
  }))
}

/**
 * Context window per family, as agy reports it in ACP (`usage_update.size`, agy 1.5.18).
 * shortcut: a name rule, since `agy models` does not say; an unknown family gets the smallest seen.
 */
export function contextWindow(id: string): number {
  if (id.startsWith('gemini')) return 1_048_576
  if (id.startsWith('claude')) return 1_000_000
  return 131_072 // gpt-oss, and any family agy adds before this rule knows it
}

/**
 * agy's Gemini and Claude models read images; its text-only gpt-oss drops them without an error.
 * shortcut: a name rule, since `agy models` does not say; add a family here when agy ships one.
 */
function hasVision(id: string): boolean {
  return !id.startsWith('gpt-oss')
}

/** The agy model id for a family and a requested effort; ids without efforts pass through. */
export function agyModelId(model: string, effort: string | undefined, families: AgentModel[]): string {
  const efforts = families.find((family) => family.id === model)?.efforts
  if (!efforts?.length) return model
  const wanted = effort === 'minimal' || effort === 'off' ? 'low' : effort
  if (wanted && efforts.includes(wanted)) return `${model}-${wanted}`
  // No or unknown effort: agy's own switcher starts at high.
  const fallback = ['high', 'medium', 'low', 'xhigh'].find((candidate) => efforts.includes(candidate))
  return `${model}-${fallback}`
}

export function classifyAgyError(text: string, retryable = false): { kind: ErrorKind } {
  // A subscription quota does not clear in seconds; the router retries rate_limited, so it is permanent.
  if (/quota reached|individual quota|upgrade your subscription/i.test(text)) return { kind: 'permanent' }
  if (/\b429\b|RESOURCE_EXHAUSTED|rate.?limit|too many requests/i.test(text)) return { kind: 'rate_limited' }
  if (
    /UNAUTHENTICATED|\b401\b|auth(entication)? required|not signed in|not logged in|please sign in|sign in again|log ?in again|interactive login/i.test(
      text,
    )
  ) {
    return { kind: 'auth_expired' }
  }
  if (/context (window|length)|too many tokens|prompt is too long/i.test(text)) return { kind: 'context_overflow' }
  if (/(invalid|unknown|unsupported) model|unknown flag|flag provided but not defined|unknown command/i.test(text)) {
    return { kind: 'permanent' }
  }
  return { kind: retryable ? 'transient' : 'permanent' }
}

/** Router outcome of one ACP turn. */
export function agyTurnResult(result: AcpTurnResult, bin: string): TurnResult {
  if (result.kind === 'aborted') return { ok: false, aborted: true }
  if (result.kind === 'failed') {
    // A binary that cannot start is a setup error, not a blip.
    if (result.spawnError) return { ok: false, kind: 'permanent', message: setupError(result.spawnError, bin) }
    // agy dying before it answered is a crash: safe to retry. An error it answered is not.
    const { kind } = classifyAgyError(`${result.message}\n${result.stderr}`, !result.rpcError)
    return { ok: false, kind, message: kind === 'auth_expired' ? signedOutError(bin, result.message) : result.message }
  }
  // The turn is cancelled on purpose once the model has made its calls.
  if (result.calls > 0) return { ok: true, usage: result.usage }
  switch (result.stopReason) {
    case 'end_turn':
    case 'max_turn_requests':
      return { ok: true, usage: result.usage }
    case 'max_tokens':
      return { ok: true, usage: result.usage, truncated: true }
    case 'refusal':
      return { ok: false, kind: 'permanent', message: 'agy refused the request' }
    default:
      return { ok: false, kind: 'transient', message: `agy ended the turn unexpectedly (${result.stopReason})` }
  }
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i

/**
 * agy keeps every session as a conversation under its data dir (~0.5 MB each, with the whole
 * flattened history and tool results). Each router call is a throwaway session, so its records go.
 * shortcut: rows in the shared conversation_summaries.db stay; prune them if that file grows.
 */
export async function forgetSession(dataDir: string, sessionId: string): Promise<void> {
  if (!UUID.test(sessionId)) return // agy's ids are uuids; anything else never becomes a path
  await Promise.all(
    [
      join('conversations', `${sessionId}.db`),
      join('conversations', `${sessionId}.db-wal`),
      join('conversations', `${sessionId}.db-shm`),
      join('brain', sessionId),
      join('annotations', `${sessionId}.pbtxt`),
    ].map((path) => rm(join(dataDir, path), { recursive: true, force: true })),
  )
}

/** `bin` is the configured agy path (empty = auto); a function is read on every call, so a saved change applies at once. */
export function createAntigravity(options: { bin?: string | (() => string); dataDir?: string } = {}): Antigravity {
  const binary = () => resolveAgyBinary(typeof options.bin === 'function' ? options.bin() : options.bin)
  const dataDir = options.dataDir ?? join(homedir(), '.gemini', 'antigravity-cli')
  let families: AgentModel[] | null = null
  const list = async () => {
    families = groupModels(await listModels(binary().path))
    return families
  }
  return {
    providerId: 'antigravity',
    displayName: 'Antigravity (CLI)',
    iconSvg: ICON_SVG,
    // A new agy session starts on gemini-4-neon-high.
    defaultModel: { vision: true, contextWindow: contextWindow('gemini-4-neon') },
    // agy's own system prompt and tool schemas: 10.7k to 19k tokens measured on a one-word prompt.
    promptOverheadTokens: 20_000,
    listModels: list,
    probe: async () => {
      const { path, source } = binary()
      let version: string | null = null
      let error: string | null = null
      try {
        const { stdout } = await execFileAsync(path, ['--version'], {
          env: childEnv(process.env),
          timeout: VERSION_TIMEOUT_MS,
        })
        version = stdout.trim() || null
      } catch (failure) {
        const code = (failure as NodeJS.ErrnoException).code
        error =
          typeof code === 'string'
            ? binaryError(failure as NodeJS.ErrnoException, path)
            : String((failure as Error).message)
      }
      return {
        binary: { path, source, version, error },
        // Presence only: the token file is never read and the key's value never leaves the worker.
        credentials: {
          token_file: existsSync(join(dataDir, 'antigravity-oauth-token')),
          // GEMINI_API_KEY alone does nothing: agy uses it only once settings.json picks the gemini provider.
          api_key: Boolean(process.env.GEMINI_API_KEY) && (await modelProvider(dataDir)) === 'gemini',
          adc: process.env.AGY_ADC_AUTH === 'true',
        },
        login: { command: loginCommand(path), cwd: homedir() },
      }
    },
    run: async (turn) => {
      if (turn.signal.aborted) return { ok: false, aborted: true }
      const bin = binary().path
      // The catalog is normally loaded at registration; a turn that beats it loads it once.
      const known = families ?? (await list().catch(() => []))
      const model = agyModelId(turn.model, turn.effort, known)
      // Fresh empty workspace per turn: nothing for agy to read, and the deny hook lives here.
      const cwd = await mkdtemp(join(tmpdir(), 'provider-antigravity-'))
      let sessionId = ''
      try {
        await mkdir(join(cwd, '.agents'))
        await writeFile(join(cwd, '.agents', 'hooks.json'), HOOKS_JSON)
        if (turn.signal.aborted) return { ok: false, aborted: true }
        const result = await runAcpTurn({
          ...turn,
          bin,
          args: ['acp', '--disable-telemetry', '--log-file', join(cwd, 'agy.log')],
          cwd,
          env: childEnv(process.env),
          modelId: model === DEFAULT_MODEL ? undefined : model,
          sessionMeta: turn.systemPrompt?.trim()
            ? { antigravity: { systemPrompt: { append: turn.systemPrompt } } }
            : undefined,
          mcpToolName: (name) => `mcp_iii_${name}`,
          onSession: (id) => {
            sessionId = id
          },
        })
        return agyTurnResult(result, bin)
      } finally {
        // runAcpTurn has waited for agy to exit, so nothing writes these files any more.
        await Promise.all([rm(cwd, { recursive: true, force: true }), sessionId && forgetSession(dataDir, sessionId)])
      }
    },
  }
}

function listModels(bin: string): Promise<AgentModel[]> {
  return new Promise((resolve, reject) => {
    const child = spawn(bin, ['models'], {
      env: childEnv(process.env),
      stdio: ['ignore', 'pipe', 'pipe'],
      detached: true,
    })
    let stdout = ''
    let stderr = ''
    const timer = setTimeout(() => {
      try {
        if (child.pid) process.kill(-child.pid, 'SIGKILL')
      } catch {
        // already gone
      }
    }, MODELS_TIMEOUT_MS)
    child.stdout.on('data', (chunk: Buffer) => {
      stdout += chunk.toString()
    })
    child.stderr.on('data', (chunk: Buffer) => {
      stderr = (stderr + chunk.toString()).slice(-4_096)
    })
    child.on('error', (error: NodeJS.ErrnoException) => {
      clearTimeout(timer)
      reject(Object.assign(new Error(setupError(error, bin)), { kind: 'permanent' }))
    })
    child.on('close', (code) => {
      clearTimeout(timer)
      if (code === 0) return resolve(parseModelList(stdout))
      // The kind tells the settings screen a signed-out agy from any other failure.
      const detail = `agy models exited with ${code}: ${stderr.trim()}`
      const { kind } = classifyAgyError(stderr)
      reject(Object.assign(new Error(kind === 'auth_expired' ? signedOutError(bin, detail) : detail), { kind }))
    })
  })
}
