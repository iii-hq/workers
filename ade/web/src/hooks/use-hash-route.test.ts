import { describe, expect, it } from 'vitest'
import {
  chatMessageFromHash,
  chatWindowFromHash,
  hashForChatWindow,
  hashForSettingsLanding,
  hashForStandalone,
  hashForWorkerPage,
  hashForWorkersConfiguration,
  normalizeLegacyControlPlaneHash,
  normalizeWorkersConfigurationHash,
  routeFromHash,
  shellForHash,
  standaloneRouteFromHash,
  workerRouteFromHash,
  workersConfigurationRouteFromHash,
} from './use-hash-route'

describe('workers configuration hash helpers', () => {
  it('builds canonical workers configuration hashes', () => {
    expect(hashForWorkersConfiguration('llm-router')).toBe(
      '#/configuration/workers/llm-router',
    )
    expect(hashForWorkersConfiguration('shell', ['fs', 'host_roots'])).toBe(
      '#/configuration/workers/shell/fs/host_roots',
    )
  })

  it('opens settings on the navigation menu only on narrow screens', () => {
    expect(hashForSettingsLanding(true)).toBe('#/configuration/workers')
    expect(hashForSettingsLanding(false)).toBe('#/configuration')
  })

  it('parses canonical workers configuration hashes', () => {
    expect(
      workersConfigurationRouteFromHash(
        '#/configuration/workers/shell/fs/host_roots',
      ),
    ).toEqual({
      open: true,
      configurationId: 'shell',
      fieldPath: ['fs', 'host_roots'],
    })
  })

  it('parses the bare configuration root as open with no selection', () => {
    expect(
      workersConfigurationRouteFromHash('#/configuration/workers'),
    ).toEqual({
      open: true,
      configurationId: null,
      fieldPath: [],
    })
    expect(
      workersConfigurationRouteFromHash('#/configuration/workers/'),
    ).toEqual({
      open: true,
      configurationId: null,
      fieldPath: [],
    })
  })

  it('parses legacy workers configuration hashes for compatibility', () => {
    expect(
      workersConfigurationRouteFromHash(
        '#/workers/configuration/llm-router/providers/openai',
      ),
    ).toEqual({
      open: true,
      configurationId: 'llm-router',
      fieldPath: ['providers', 'openai'],
    })
  })

  it('normalizes legacy worker configuration hashes', () => {
    expect(normalizeWorkersConfigurationHash('#/workers/configuration')).toBe(
      '#/configuration/workers',
    )
    expect(normalizeWorkersConfigurationHash('#/workers/configuration/')).toBe(
      '#/configuration/workers',
    )
    expect(
      normalizeWorkersConfigurationHash(
        '#/workers/configuration/shell/fs/host_roots',
      ),
    ).toBe('#/configuration/workers/shell/fs/host_roots')
    expect(
      normalizeWorkersConfigurationHash('#/configuration/workers/shell'),
    ).toBeNull()
  })

  it('returns a closed route for non-configuration hashes', () => {
    expect(workersConfigurationRouteFromHash('#/workers')).toEqual({
      open: false,
      configurationId: null,
      fieldPath: [],
    })
  })

  it('routes canonical and legacy configuration hashes to settings', () => {
    expect(routeFromHash('#/configuration/workers/browser')).toBe(
      'configuration',
    )
    expect(routeFromHash('#/workers/configuration/browser')).toBe(
      'configuration',
    )
    expect(routeFromHash('#/workers')).toBe('workers')
  })
})

describe('isolated worker route', () => {
  it('redirects the retired route to the Control plane workspace page', () => {
    expect(normalizeLegacyControlPlaneHash('#/tower')).toBe(
      '#/workspace/control-plane',
    )
    expect(normalizeLegacyControlPlaneHash('#/workers')).toBeNull()
    expect(routeFromHash('#/tower')).toBeNull()
    expect(routeFromHash('#/workspace/control-plane')).toBe('ext:control-plane')
    expect(workerRouteFromHash('#/worker/control-plane')).toEqual({
      scope: 'control-plane',
      pageId: null,
      context: null,
    })
  })

  it('parses scope, page id and context', () => {
    expect(workerRouteFromHash('#/worker/state')).toEqual({
      scope: 'state',
      pageId: null,
      context: null,
    })
    expect(workerRouteFromHash('#/worker/kanban/ticket')).toEqual({
      scope: 'kanban',
      pageId: 'ticket',
      context: null,
    })
    expect(
      workerRouteFromHash(
        '#/worker/kanban/ticket?context=%7B%22id%22%3A%22T-1%22%7D',
      ),
    ).toEqual({ scope: 'kanban', pageId: 'ticket', context: { id: 'T-1' } })
  })

  it('round-trips through hashForWorkerPage, context included', () => {
    const context = { id: 'a+b', nested: [1, { ok: true }] }
    expect(workerRouteFromHash(hashForWorkerPage('x', 'p', context))).toEqual({
      scope: 'x',
      pageId: 'p',
      context,
    })
    expect(hashForWorkerPage('x', 'p')).toBe('#/worker/x/p')
    expect(hashForWorkerPage('x', 'p', null)).toBe('#/worker/x/p')
    expect(hashForWorkerPage('x', null)).toBe('#/worker/x')
  })

  it('names the standalone surfaces: a worker page or the traces explorer', () => {
    expect(standaloneRouteFromHash('#/traces')).toEqual({ kind: 'traces' })
    expect(standaloneRouteFromHash('#/worker/ide')).toEqual({
      kind: 'worker',
      scope: 'ide',
      pageId: null,
      context: null,
    })
    expect(standaloneRouteFromHash('#/workers')).toBeNull()
    expect(standaloneRouteFromHash('#/configuration')).toBeNull()
    expect(standaloneRouteFromHash('#/')).toBeNull()
    expect(hashForStandalone({ kind: 'traces' })).toBe('#/traces')
    expect(
      hashForStandalone({
        kind: 'worker',
        scope: 'ide',
        pageId: 'ide',
        context: { a: 1 },
      }),
    ).toBe(hashForWorkerPage('ide', 'ide', { a: 1 }))
  })

  it('tolerates a malformed context and rejects other hashes', () => {
    expect(workerRouteFromHash('#/worker/x/p?context=nope')).toEqual({
      scope: 'x',
      pageId: 'p',
      context: null,
    })
    expect(workerRouteFromHash('#/worker/')).toBeNull()
    expect(workerRouteFromHash('#/workers')).toBeNull()
    expect(workerRouteFromHash('#/ext/state')).toBeNull()
    // The app's own router never claims it either: the shell is chosen at boot.
    expect(routeFromHash('#/worker/state')).toBeNull()
  })
})

describe("a chat's own window", () => {
  it.each([
    's_1',
    'claude-code::7f3a',
    'a/b/c',
    'with space',
    '100%',
    '%2F',
    'q?x=1&y#z',
    'žluťoučký 🐎',
    '..',
  ])('goes to the address and back: %s', (id) => {
    const hash = hashForChatWindow(id)
    expect(chatWindowFromHash(hash)).toBe(id)
    // The browser keeps the address as it was built.
    expect(new URL(hash, 'http://localhost/').hash).toBe(hash)
  })

  it('reads an address typed without encoding', () => {
    expect(chatWindowFromHash('#/chat/a/b')).toBe('a/b')
    expect(chatWindowFromHash('#/chat/50%')).toBe('50%')
  })

  it('can name a message in the chat', () => {
    const hash = hashForChatWindow('a?b', 'e_1&2')
    expect(chatWindowFromHash(hash)).toBe('a?b')
    expect(chatMessageFromHash(hash)).toBe('e_1&2')
    expect(shellForHash(hash)).toBe(shellForHash(hashForChatWindow('a?b')))
    expect(chatMessageFromHash('#/chat/s_1')).toBeNull()
    expect(chatMessageFromHash('#/chat/s_1?message=')).toBeNull()
    expect(chatMessageFromHash('#/worker/x?message=e_1')).toBeNull()
  })

  it('names no chat without an id, and #/chat keeps its default view', () => {
    for (const hash of ['#/chat', '#/chat/', '#/chat/%20', '#/chats/x', '']) {
      expect(chatWindowFromHash(hash)).toBeNull()
    }
    expect(routeFromHash('#/chat')).toBe('traces')
  })

  it('is no settings route, so closing settings over it works', () => {
    expect(routeFromHash('#/chat/s_1')).toBe('traces')
  })

  it('is a shell of its own, one per chat', () => {
    expect(shellForHash('#/chat/s_1')).toBe('chat:s_1')
    expect(shellForHash('#/chat/s_2')).not.toBe(shellForHash('#/chat/s_1'))
    expect(shellForHash('#/worker/ide')).toBe('standalone')
    expect(shellForHash('#/traces')).toBe('standalone')
    for (const hash of ['', '#/', '#/chat', '#/workers']) {
      expect(shellForHash(hash)).toBe('app')
    }
    expect(shellForHash('#/configuration/workers/shell')).toBeNull()
  })
})
