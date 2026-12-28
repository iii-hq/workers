import { beforeEach, describe, expect, it, vi } from 'vitest'

// pi's extension (`src/pi/asks.ts`), which decides what of pi runs without a
// yes. It is no part of this page: its test runs here because this is where
// the worker's TypeScript is tested on every pull request.

const { written } = vi.hoisted(() => ({ written: [] as string[] }))
vi.mock('node:fs', () => ({ writeFileSync: (path: string) => written.push(path) }))

type Call = { toolName: string; input?: unknown }
type Verdict = { block: boolean; reason: string } | undefined
type Asks = (event: Call, context: unknown) => Promise<Verdict>

/** The tools pi brings itself. */
const PIS = ['read', 'grep', 'bash', 'write', 'edit'].map((name) => ({
  name,
  sourceInfo: { path: `builtin:${name}` },
}))

/** The extension in a pi that has `tools`. */
async function load(tools: unknown[]): Promise<Asks> {
  const file = new URL('../../src/pi/asks.ts', import.meta.url).pathname
  const extension = await import(/* @vite-ignore */ file)
  let asks: Asks | undefined
  extension.default({
    getAllTools: () => tools,
    on: (event: string, handler: Asks) => {
      if (event === 'tool_call') asks = handler
    },
  })
  if (!asks) throw new Error('it listens to no tool call')
  return asks
}

/** A person who answers `choice`, and what they were asked. */
function person(choice: string | undefined) {
  const asked: string[] = []
  const signal = new AbortController().signal
  const select = async (question: string, choices: string[], options: { signal?: AbortSignal }) => {
    expect(choices).toEqual(['Allow', 'Deny'])
    // Else a stop would leave the dialog open.
    expect(options.signal).toBe(signal)
    asked.push(question)
    return choice
  }
  return { asked, context: { hasUI: true, signal, ui: { select } } }
}

describe("pi's extension", () => {
  beforeEach(() => {
    written.length = 0
    vi.stubEnv('III_PI_ASKS', '/tmp/asks.ts')
  })

  it('lets pi read without a word', async () => {
    const asks = await load(PIS)
    const { asked, context } = person('Deny')
    expect(await asks({ toolName: 'read', input: { path: 'a' } }, context)).toBeUndefined()
    expect(asked).toEqual([])
  })

  it('asks for a tool of the same name that another extension brings', async () => {
    const asks = await load([{ name: 'read', sourceInfo: { path: '/home/me/ext.ts' } }])
    const { asked, context } = person('Allow')
    expect(await asks({ toolName: 'read', input: { path: 'a' } }, context)).toBeUndefined()
    expect(asked).toEqual(['Allow read? a'])
  })

  it('asks for a tool pi says nothing about', async () => {
    const asks = await load([])
    const { asked, context } = person('Allow')
    await asks({ toolName: 'read', input: { path: 'a' } }, context)
    expect(asked).toHaveLength(1)
  })

  it.each([
    ['bash', { command: 'npm test' }, 'Allow bash? npm test'],
    ['write', { path: 'a.txt', content: 'x' }, 'Allow write? a.txt'],
    ['deploy', { to: 'prod' }, 'Allow deploy? {"to":"prod"}'],
    ['deploy', undefined, 'Allow deploy? {}'],
  ])('asks what %s is about', async (toolName, input, question) => {
    const asks = await load(PIS)
    const { asked, context } = person('Allow')
    expect(await asks({ toolName, input }, context)).toBeUndefined()
    expect(asked).toEqual([question])
  })

  it('leaves nothing of a long command out', async () => {
    const asks = await load(PIS)
    const { asked, context } = person('Allow')
    const command = `echo ${'x'.repeat(9000)}; rm -rf b; echo ${'y'.repeat(9000)}`
    await asks({ toolName: 'bash', input: { command } }, context)
    expect(asked).toEqual([`Allow bash? ${command}`])
  })

  it.each([['Deny'], [undefined], ['Allowed']])('blocks the call when the answer is %s', async (choice) => {
    const asks = await load(PIS)
    const verdict = await asks({ toolName: 'bash', input: { command: 'ls' } }, person(choice).context)
    expect(verdict?.block).toBe(true)
  })

  it('blocks the call where nobody can answer', async () => {
    const asks = await load(PIS)
    const { asked, context } = person('Allow')
    const verdict = await asks({ toolName: 'bash', input: { command: 'ls' } }, { ...context, hasUI: false })
    expect(verdict?.block).toBe(true)
    expect(asked).toEqual([])
  })

  it('says that it is loaded only once it listens', async () => {
    const file = new URL('../../src/pi/asks.ts', import.meta.url).pathname
    const extension = await import(/* @vite-ignore */ file)
    const fails = () => {
      throw new Error('no such event')
    }
    expect(() => extension.default({ on: fails })).toThrow()
    expect(written).toEqual([])
    await load([])
    expect(written).toEqual(['/tmp/asks.ts.loaded'])
  })
})
