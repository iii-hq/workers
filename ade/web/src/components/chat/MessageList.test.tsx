import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import type {
  AssistantMessage,
  FunctionCallMessage,
  Message,
  ThoughtMessage,
  UserMessage,
} from '@/types/chat'
import {
  liveAppendedKeys,
  MessageList,
  resolveEmptyState,
  unloadedEntryIds,
} from './MessageList'

function call(id: string): FunctionCallMessage {
  return {
    id,
    role: 'function-call',
    functionId: 'shell::run',
    description: `call ${id}`,
    input: { command: id },
    output: { ok: true },
    createdAt: 0,
  }
}

function observeCall(id: string): FunctionCallMessage {
  return {
    id,
    role: 'function-call',
    functionId: 'harness::observe',
    input: {
      function_id: 'state::on-changed',
      filters: {
        'input.scope': { $eq: 'ops' },
        'input.key': { $eq: 'build' },
      },
    },
    output: { observer_id: `observer-${id}` },
    createdAt: 0,
  }
}

function assistant(
  id: string,
  content: string,
  stopReason: AssistantMessage['stopReason'],
): AssistantMessage {
  return {
    id,
    role: 'assistant',
    content,
    stopReason,
    createdAt: 0,
  }
}

function transcript(): Message[] {
  return [
    assistant('intro', 'I will inspect the implementation.', 'function_call'),
    call('c1'),
    call('c2'),
    call('c3'),
    assistant(
      'progress',
      'The implementation uses one shared mapper; next I will update it.',
      'function_call',
    ),
    call('c4'),
    assistant('final', 'The update is complete.', 'end'),
  ]
}

describe('MessageList function-call groups', () => {
  it('keeps an observe call visible with its antenna marker when collapsed', () => {
    const html = renderToStaticMarkup(
      <MessageList messages={[observeCall('registration'), call('c1')]} />,
    )

    expect(html).toContain('data-message-row="registration"')
    expect(html).toContain(
      'data-timeline-activity-kind="observer-registration"',
    )
    expect(html).toContain('data-iii-icon="radio-tower"')
    expect(html).toContain('data-timeline-activity-kind="function"')
    expect(html).not.toContain('data-function-display-slot=""')
  })

  it('folds a settled batch behind its head, and leaves one call as its row', () => {
    const html = renderToStaticMarkup(<MessageList messages={transcript()} />)

    // The first three fold and mount nothing; the fourth is on its own.
    expect(html.match(/data-message-role="function-call"/g)).toHaveLength(1)
    expect(html).toContain('data-message-row="c4"')
    expect(
      html.match(/class="chat-activity-item" data-visible="false"/g),
    ).toHaveLength(3)
    expect(html.match(/class="[^"]*chat-tool-group__head"/g)).toHaveLength(1)
    expect(html).toContain('Agent called 3 functions · show all')
    expect(html).toContain(
      'The implementation uses one shared mapper; next I will update it.',
    )
    expect(html).toContain('The update is complete.')
  })

  it('folds harness::todo calls into one checklist notice', () => {
    const todo = (id: string): FunctionCallMessage => ({
      ...call(id),
      functionId: 'harness::todo',
      input: { items: [{ label: 'A', status: 'pending' }] },
    })
    const html = renderToStaticMarkup(
      <MessageList
        messages={[todo('t1'), call('c1'), todo('t2')]}
        defaultOpenCalls
      />,
    )

    expect(html).not.toContain('harness::todo')
    expect(html).not.toContain('data-message-row="t1"')
    expect(html).toContain('data-message-row="t1:checklist"')
    expect(html).toContain('Checklist started · 1 step')
    expect(html).toContain('data-message-row="c1"')
  })

  it('renders every call when groups default to expanded', () => {
    const html = renderToStaticMarkup(
      <MessageList messages={transcript()} defaultOpenCalls />,
    )

    expect(html.match(/data-message-role="function-call"/g)).toHaveLength(4)
    expect(
      html.match(/class="chat-activity-item" data-visible="false"/g),
    ).toBeNull()
    expect(html).toContain('show less')
  })

  it('reveals a collapsed call targeted by an external landing', () => {
    const html = renderToStaticMarkup(
      <MessageList messages={transcript()} focusMessageId="c1" />,
    )

    // c1 hides behind the first group's collapse; the landing request must
    // expand that group in the same render so the row exists to center.
    expect(html.match(/data-message-role="function-call"/g)).toHaveLength(4)
    expect(
      html.match(/class="chat-activity-item" data-visible="false"/g),
    ).toBeNull()
    expect(html).toContain('data-message-row="c1"')
    expect(html).toContain('show less')
  })

  it('keeps groups collapsed when the landing target is visible elsewhere', () => {
    const html = renderToStaticMarkup(
      <MessageList messages={transcript()} focusMessageId="intro" />,
    )

    expect(html.match(/data-message-role="function-call"/g)).toHaveLength(1)
    expect(html).not.toContain('data-message-id="c1"')
    expect(html).toContain('show all')
  })

  it('groups calls across finished thoughts and folds the thoughts into one row', () => {
    const completedThought = (id: string): ThoughtMessage => ({
      id,
      role: 'thought',
      content: `reasoning ${id}`,
      durationMs: 100,
      streaming: false,
      createdAt: 0,
    })
    const html = renderToStaticMarkup(
      <MessageList
        transcriptHydrated={false}
        messages={[
          call('c1'),
          completedThought('t1'),
          call('c2'),
          call('c3'),
          completedThought('t2'),
          call('c4'),
        ]}
      />,
    )

    expect(html.match(/data-function-call-group=""/g)).toHaveLength(1)
    expect(html).toContain('data-function-call-count="4"')
    expect(html).toContain('Agent called 4 functions')
    expect(html).not.toContain('Agent called 2 functions')
    expect(html).toContain('reasoning t1')
    expect(html).toContain('reasoning t2')
    // Both thoughts stack under the group, so they read as one fold.
    expect(html.match(/data-state="done"/g)).toHaveLength(1)
    expect(html).toContain('Thought for')
  })

  it('reveals a hidden notification pair when the landing targets its notification', () => {
    const notification: UserMessage = {
      id: 'e_fire_obs_1_1',
      role: 'user',
      content: '[notification] build: {"ok":true}',
      createdAt: 0,
      notification: true,
    }
    const fired: Message = {
      id: 'e_obsfired_obs_1_1',
      role: 'system',
      kind: 'observer-fired',
      content: 'build · notified this chat',
      observer: {
        observer_id: 'obs_1',
        target: 'harness::send',
        once: false,
        retired: false,
        fired_at: 1,
      },
      createdAt: 0,
    }
    const html = renderToStaticMarkup(
      <MessageList
        messages={[notification, fired, call('c1'), call('c2')]}
        focusMessageId="e_fire_obs_1_1"
      />,
    )

    // The pair collapses to one row carrying both entry ids; the absorbed
    // notification id must reveal it and be findable on the row.
    expect(html).toContain(
      'data-message-row="e_obsfired_obs_1_1 e_fire_obs_1_1"',
    )
  })

  it('exposes a pending approval as a focusable, named action target', () => {
    const pending: FunctionCallMessage = {
      ...call('approval'),
      pendingApproval: true,
      sessionId: 'session-1',
      functionCallId: 'function-call-1',
    }
    const html = renderToStaticMarkup(
      <MessageList messages={[pending]} onResolveApproval={async () => {}} />,
    )

    expect(html).toContain('data-message-id="approval"')
    expect(html).toContain('aria-label="action required for shell::run"')
    expect(html).toContain('tabindex="-1"')
    expect(html).toContain('data-approval-actions=""')
  })

  it('names the namespace of a pending call held in another namespace', () => {
    const pending: FunctionCallMessage = {
      ...call('approval'),
      functionId: 'state::list',
      pendingApproval: true,
      sessionId: 'session-1',
      functionCallId: 'function-call-1',
      namespace: 'laptop',
    }
    const html = renderToStaticMarkup(
      <MessageList
        messages={[pending]}
        onResolveApproval={async () => {}}
        onAlwaysAllow={async () => {}}
      />,
    )

    expect(html).toContain(
      'aria-label="action required for state::list in namespace laptop"',
    )
    expect(html).toContain(
      'Execution is paused until you approve or deny this call in namespace laptop.',
    )
    expect(html).toContain(
      'title="approve and stop asking for state::list in namespace laptop in the chat that made this call"',
    )
  })

  it('renders the waiting indicator while the model is pending', () => {
    const user: UserMessage = {
      id: 'user-1',
      role: 'user',
      content: 'Build the feature.',
      createdAt: 0,
    }
    const html = renderToStaticMarkup(
      <MessageList
        messages={[user]}
        isThinking
        thinkingDetail="dispatching model"
      />,
    )

    expect(html).toContain('data-model-waiting=""')
    expect(html).toContain('aria-label="dispatching model"')
  })
})

describe('MessageList replies and days', () => {
  const at = (day: number, hour: number) =>
    new Date(2026, 11, day, hour).getTime()
  const said = (id: string, role: 'user' | 'assistant', createdAt: number) =>
    ({ id, role, content: `Words of ${id}.`, createdAt }) as Message
  const turn = [
    said('u1', 'user', at(29, 9)),
    said('a1', 'assistant', at(29, 9)),
    call('shell::exec'),
    said('a2', 'assistant', at(29, 10)),
  ]
  const count = (html: string, part: string) => html.split(part).length - 1

  it('closes a turn with one foot, and keeps the actions of what came before', () => {
    const html = renderToStaticMarkup(<MessageList messages={turn} />)
    expect(count(html, 'data-reply-footer=""')).toBe(1)
    expect(count(html, 'data-reply-part-actions=""')).toBe(1)
    expect(html.indexOf('data-reply-footer')).toBeGreaterThan(
      html.indexOf('Words of a2.'),
    )
  })

  it('draws a line with the day where another one starts', () => {
    const html = renderToStaticMarkup(
      <MessageList messages={[...turn, said('u2', 'user', at(31, 9))]} />,
    )
    expect(count(html, 'data-day-divider=""')).toBe(1)
    expect(html.indexOf('data-day-divider')).toBeLessThan(
      html.indexOf('Words of u2.'),
    )
  })
})

/* Only rows appended since the last commit get the live appear animation.
   Rows inserted INTO history (an older page prepended, a placeholder swapped
   for its whole entry) are old news and must not look like fresh messages. */
describe('liveAppendedKeys', () => {
  it('animates rows appended after the newest known row', () => {
    expect([...liveAppendedKeys(['a', 'b'], ['a', 'b', 'c', 'd'])]).toEqual([
      'c',
      'd',
    ])
  })

  it('never animates a page prepended above the known rows', () => {
    expect([
      ...liveAppendedKeys(['m', 'n'], ['h1', 'h2', 'h3', 'm', 'n']),
    ]).toEqual([])
  })

  it('ignores rows re-keyed inside history while still animating the tail', () => {
    // `a:1` replaced `a:0` when its whole entry landed; `z` arrived live.
    expect([
      ...liveAppendedKeys(['a:0', 'b', 'c'], ['a:1', 'b', 'c', 'z']),
    ]).toEqual(['z'])
  })

  it('anchors on the newest known row that survived', () => {
    // The optimistic last row was replaced by its durable id: that
    // replacement is the live one, not the older rows around it.
    expect([
      ...liveAppendedKeys(['a', 'e_idem_1'], ['a', 'e_durable_1']),
    ]).toEqual(['e_durable_1'])
    // With no known row left, everything new is live (first live message).
    expect([...liveAppendedKeys([], ['x'])]).toEqual(['x'])
  })
})

/* The loaded window's top edge: the row above the first message says where
   the history stands, and placeholders from a paged read still count in
   the group's disclosure and render as skeletons rather than empty panes. */
describe('MessageList paged history', () => {
  function unloadedCall(id: string, resultEntryId?: string) {
    return {
      ...call(id),
      input: undefined,
      output: undefined,
      unloaded: true,
      ...(resultEntryId ? { resultEntryId } : {}),
    } satisfies FunctionCallMessage
  }

  it('says when earlier messages are loading', () => {
    const html = renderToStaticMarkup(
      <MessageList
        messages={transcript()}
        history={{ hasMore: true, oldestEntryId: 'intro', loadingOlder: true }}
      />,
    )
    expect(html).toContain('data-history-edge="loading"')
    expect(html).toContain('Loading earlier messages…')
  })

  it('marks the beginning of the conversation when nothing is above', () => {
    const html = renderToStaticMarkup(
      <MessageList messages={transcript()} history={{ hasMore: false }} />,
    )
    expect(html).toContain('data-history-edge="beginning"')
    expect(html).toContain('Beginning of conversation')
  })

  it('says there who started the chat, once its beginning is loaded', () => {
    const at = (hasMore: boolean) =>
      renderToStaticMarkup(
        <MessageList
          messages={transcript()}
          history={{ hasMore }}
          startedBy="Started by the schedule “Morning check”"
          onLoadOlder={() => {}}
        />,
      )
    expect(at(false)).toContain('>Started by the schedule “Morning check”<')
    expect(at(false)).not.toContain('Beginning of conversation')
    expect(at(true)).not.toContain('Started by')
  })

  it('offers a retry when the last page failed', () => {
    const html = renderToStaticMarkup(
      <MessageList
        messages={transcript()}
        history={{ hasMore: true, oldestEntryId: 'intro', error: 'timeout' }}
        onLoadOlder={() => {}}
      />,
    )
    expect(html).toContain('data-history-edge="error"')
    expect(html).toContain('Earlier messages failed to load')
    expect(html).toContain('>Retry</button>')
  })

  /* Nothing loads on its own while the reader sits at the tail, so the edge
     row must offer the way up explicitly: it is the only way for a first
     page too short to scroll, and a visible promise for the rest. */
  it('offers to load earlier messages instead of prefetching them', () => {
    const html = renderToStaticMarkup(
      <MessageList
        messages={transcript()}
        history={{ hasMore: true, oldestEntryId: 'intro' }}
        onLoadOlder={() => {}}
      />,
    )
    expect(html).toContain('data-history-edge="more"')
    expect(html).toContain('>Load earlier messages</button>')
  })

  /* The first paint of an open is veiled: the list is laid out (so the tail
     jump and the settle happen for real) but invisible, with the loading
     line in front, until layout goes quiet. What the reader then sees is
     final. */
  it('opens veiled behind a loading line', () => {
    const html = renderToStaticMarkup(
      <MessageList
        messages={transcript()}
        history={{ hasMore: true, oldestEntryId: 'intro' }}
      />,
    )
    expect(html).toContain('data-transcript-opening=""')
    // Opacity, not visibility: status layers set `visibility: visible` on
    // themselves and would show through an inherited `hidden`.
    expect(html).toMatch(/data-message-list=""[^>]*class="[^"]*\bopacity-0\b/)
    expect(html).not.toMatch(
      /data-message-list=""[^>]*class="[^"]*\binvisible\b/,
    )
    expect(html).toContain('data-transcript-loading=""')
    expect(html).toContain('Loading conversation…')
    // The message content is still in the document behind the veil.
    expect(html).toContain('data-message-row=')
  })

  /* An existing session starts with no messages until its durable transcript
     is read. That moment is a load, not a new session: the welcome hero must
     wait for hydration, or it pops in front of a conversation that exists. */
  it('does not show the welcome hero before an existing transcript hydrates', () => {
    const loading = renderToStaticMarkup(
      <MessageList messages={[]} transcriptHydrated={false} />,
    )
    expect(loading).not.toContain('What would you like to build?')
    expect(loading).toContain('data-transcript-opening=""')
    expect(loading).toContain('data-transcript-loading=""')

    const hydrated = renderToStaticMarkup(
      <MessageList messages={[]} transcriptHydrated />,
    )
    expect(hydrated).toContain('What would you like to build?')
    expect(hydrated).not.toContain('data-transcript-loading=""')
  })

  it('renders no edge row without history or without messages', () => {
    expect(
      renderToStaticMarkup(<MessageList messages={transcript()} />),
    ).not.toContain('data-history-edge')
    expect(
      renderToStaticMarkup(
        <MessageList messages={[]} history={{ hasMore: false }} isThinking />,
      ),
    ).not.toContain('data-history-edge')
  })

  it('renders a placeholder call as a skeleton card', () => {
    const html = renderToStaticMarkup(
      <MessageList messages={[unloadedCall('p1', 'e_r1')]} defaultOpenCalls />,
    )
    expect(html).toContain('data-unloaded=""')
    expect(html).toContain('data-function-call-skeleton=""')
    expect(html).toContain('call p1')
    // No request pane: there are no arguments to show yet.
    expect(html).not.toContain('>request<')
  })

  it('counts placeholders in the group disclosure', () => {
    const html = renderToStaticMarkup(
      <MessageList
        messages={[
          assistant('intro', 'Working through it.', 'function_call'),
          unloadedCall('p1', 'e_r1'),
          unloadedCall('p2', 'e_r2'),
          call('c3'),
        ]}
      />,
    )
    expect(html).toContain('Agent called 3 functions')
    expect(html).toContain('show all')
    // Folded: no call is mounted; the placeholders wait for "show all" and
    // are never fetched just to be hidden.
    expect(html).not.toContain('data-message-role="function-call"')
    expect(html).not.toContain('data-unloaded=""')
  })

  it('names the entries a placeholder row needs', () => {
    expect(
      unloadedEntryIds([
        unloadedCall('e_a1:2', 'e_r1'),
        unloadedCall('e_a1:3'),
        unloadedCall('e_r9'),
        call('loaded'),
      ]),
    ).toEqual(['e_a1', 'e_r1', 'e_r9'])
  })
})

describe('resolveEmptyState', () => {
  const ctx = {
    harnessStatus: { present: true, loading: false, installing: false },
    modelOptions: [],
    catalogLoading: false,
  } as unknown as Parameters<typeof resolveEmptyState>[0]

  it('asks for a provider when iii has no model', () => {
    expect(resolveEmptyState(ctx, 'route').variant).toBe('no-provider')
  })

  it('does not ask a chat on another harness for an iii provider', () => {
    expect(
      resolveEmptyState(ctx, 'route', undefined, undefined, true).variant,
    ).toBe('ready')
  })
})
