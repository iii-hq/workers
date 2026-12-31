import { briefOf } from '@iii-dev/console-ui/result-brief'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type {
  Attachment,
  FunctionCallMessage,
  Message,
  ThoughtMessage,
} from '@/types/chat'
import {
  applyEntryUpsert,
  applyFcallPatch,
  clearTransientFlags,
  entrySegments,
  imageBlockAttachment,
  inChainOrder,
  isCallSettled,
  observerFiredSummary,
  prependTranscript,
  queuedRowText,
  splitReactionTask,
  timeThought,
  transcriptToMessages,
} from './entry-mapper'
import { heldCall } from './stored-records'
import type { AgentMessage, TranscriptItem } from './types'

function userItem(
  entryId: string,
  text: string,
  origin?: TranscriptItem['origin'],
): TranscriptItem {
  return {
    entry_id: entryId,
    ...(origin ? { origin } : {}),
    message: { role: 'user', content: [{ type: 'text', text }], timestamp: 1 },
  }
}

function assistantItem(
  entryId: string,
  content: Extract<AgentMessage, { role: 'assistant' }>['content'],
  stopReason: Extract<
    AgentMessage,
    { role: 'assistant' }
  >['stop_reason'] = 'end',
): TranscriptItem {
  return {
    entry_id: entryId,
    message: {
      role: 'assistant',
      content,
      stop_reason: stopReason,
      model: 'm',
      provider: 'p',
      timestamp: 2,
    },
  }
}

function resultItem(
  entryId: string,
  functionCallId: string,
  text: string,
  isError = false,
): TranscriptItem {
  return {
    entry_id: entryId,
    message: {
      role: 'function_result',
      function_call_id: functionCallId,
      function_id: 'shell::run',
      content: [{ type: 'text', text }],
      details: {},
      is_error: isError,
      timestamp: 3,
    },
  }
}

describe('entrySegments', () => {
  it('maps a user entry to one user message whose id IS the entry id', () => {
    const [msg] = entrySegments(userItem('msg-1-user-0', 'hello'))
    expect(msg).toMatchObject({
      id: 'msg-1-user-0',
      role: 'user',
      content: 'hello',
    })
  })

  it('preserves the assistant stop reason for progress grouping', () => {
    const [msg] = entrySegments(
      assistantItem(
        'msg-2-assistant-0',
        [
          {
            type: 'text',
            text: 'The scan found two matches; next I will edit.',
          },
        ],
        'function_call',
      ),
    )

    expect(msg).toMatchObject({
      role: 'assistant',
      stopReason: 'function_call',
    })
  })

  it('collapses attached-file blocks into chips instead of dumping content', () => {
    const item: TranscriptItem = {
      entry_id: 'msg-2-user-0',
      message: {
        role: 'user',
        content: [
          { type: 'text', text: 'review #file(src/a.rs) please' },
          {
            type: 'text',
            text: '<attached-file path="src/a.rs" size="12" total-lines="1">\nfn main() {}\n</attached-file>',
          },
          {
            type: 'text',
            text: '<attached-file path="gone.txt" error="not found" />',
          },
          {
            type: 'text',
            text: '<attached-file path="src/b.rs" lines="3-4" size="900">\nb\n</attached-file>',
          },
        ],
        timestamp: 1,
      },
    }
    const [msg] = entrySegments(item)
    expect(msg).toMatchObject({
      role: 'user',
      content: 'review #file(src/a.rs) please',
      attachments: [
        {
          id: 'mention-src/a.rs',
          name: 'src/a.rs',
          size: 12,
          type: 'text/x-file-mention',
        },
        {
          id: 'mention-gone.txt',
          name: 'gone.txt (not found)',
          size: 0,
          type: 'text/x-file-mention',
        },
        {
          id: 'mention-src/b.rs:3-4',
          name: 'src/b.rs:3-4',
          size: 900,
          type: 'text/x-file-mention',
        },
      ],
    })
    expect((msg as { content: string }).content).not.toContain('fn main')
  })

  /* A pasted screenshot IS the message's content for a vision model. Dropping
     the block on the way in would leave a reloaded conversation showing the
     question with no sign a picture went with it. */
  it('turns image blocks into chips that keep their thumbnail', () => {
    const item: TranscriptItem = {
      entry_id: 'msg-3-user-0',
      message: {
        role: 'user',
        content: [
          { type: 'text', text: 'what is wrong with this screen?' },
          { type: 'image', mime: 'image/png', data: 'AAAA' },
        ],
        timestamp: 1,
      },
    }
    const [msg] = entrySegments(item)
    expect(msg).toMatchObject({
      role: 'user',
      content: 'what is wrong with this screen?',
      attachments: [
        {
          id: 'image-1',
          name: 'image 1',
          type: 'image/png',
          dataUrl: 'data:image/png;base64,AAAA',
        },
      ],
    })
  })

  /* A `file` block is the reference to the stored original. Alone it is the
     whole chip; next to the expansion of the same file it must NOT become a
     second chip, because the console sends both for every attachment. */
  describe('file blocks', () => {
    const fileBlock = {
      type: 'file' as const,
      attachment_id: 'a_1',
      name: 'report.pdf',
      mime: 'application/pdf',
      size: 12345,
    }

    it('turns a lone file block into a downloadable chip', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-5-user-0',
        message: {
          role: 'user',
          content: [{ type: 'text', text: 'read this' }, fileBlock],
          timestamp: 1,
        },
      })
      expect(msg).toMatchObject({
        role: 'user',
        content: 'read this',
        attachments: [
          {
            id: 'a_1',
            name: 'report.pdf',
            size: 12345,
            type: 'application/pdf',
            attachmentId: 'a_1',
          },
        ],
      })
    })

    /* The send lays a reference among the text blocks where its chip sat,
       so the words read before it are its place in the message. */
    it('reads where each chip sat from where its file block is', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-5b-user-0',
        message: {
          role: 'user',
          content: [
            { type: 'text', text: 'compare ' },
            fileBlock,
            { type: 'text', text: ' with this' },
            { ...fileBlock, attachment_id: 'a_2', name: 'other.pdf' },
          ],
          timestamp: 1,
        },
      })
      expect(msg).toMatchObject({
        content: 'compare  with this',
        attachments: [
          { id: 'a_1', offset: 8 },
          { id: 'a_2', offset: 18 },
        ],
      })
    })

    it('reads where each chip sat from its mark in the words', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-5b-user-1',
        message: {
          role: 'user',
          content: [
            {
              type: 'text',
              text: 'compare @attachment(id="a_2") with @attachment(id="a_1")',
            },
            fileBlock,
            { ...fileBlock, attachment_id: 'a_2', name: 'other.pdf' },
          ],
          timestamp: 1,
        },
      })
      expect(msg).toMatchObject({
        content: 'compare  with ',
        attachments: [
          { id: 'a_2', offset: 8 },
          { id: 'a_1', offset: 14 },
        ],
      })
    })

    it('tells a place at the end from no place at all', () => {
      const picture = (id: string) => [
        {
          ...fileBlock,
          attachment_id: id,
          name: 'image.png',
          mime: 'image/png',
        },
        {
          type: 'image' as const,
          mime: 'image/png',
          data: 'AA',
          attachment_id: id,
        },
      ]
      const [a, aPicture] = picture('a')
      const [b, bPicture] = picture('b')
      const words = { type: 'text' as const, text: 'look' }
      const trailing = (content: unknown[]) => {
        const [msg] = entrySegments({
          entry_id: 'msg-5d-user-0',
          message: { role: 'user', content, timestamp: 1 },
        } as Parameters<typeof entrySegments>[0])
        const { attachments = [] } = msg as { attachments?: Attachment[] }
        return attachments.map((chip) => chip.trailing ?? false)
      }
      expect(trailing([words, a, aPicture, b, bPicture])).toEqual([
        false,
        false,
      ])
      // As every message was sent before: the pictures after everything.
      expect(trailing([words, a, b, aPicture, bPicture])).toEqual([true, true])
    })

    it('keeps the place of a picture that was sent without a reference', () => {
      const picture = { type: 'image' as const, mime: 'image/png', data: 'AA' }
      const [msg] = entrySegments({
        entry_id: 'msg-5c-user-0',
        message: {
          role: 'user',
          content: [
            { type: 'text', text: 'see ' },
            picture,
            { type: 'text', text: ' now' },
            picture,
          ],
          timestamp: 1,
        },
      })
      const { attachments = [] } = msg as { attachments?: Attachment[] }
      expect(attachments.map(({ offset }) => offset)).toEqual([4, undefined])
    })

    it('folds a file block into its attached-file expansion as one chip', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-6-user-0',
        message: {
          role: 'user',
          content: [
            { type: 'text', text: 'summarise' },
            {
              type: 'text',
              text: '<attached-file path="report.pdf" size="12345" format="pdf-markdown">\n# Report\n</attached-file>',
            },
            fileBlock,
          ],
          timestamp: 1,
        },
      })
      const attachments = (msg as { attachments: unknown[] }).attachments
      expect(attachments).toHaveLength(1)
      expect(attachments[0]).toMatchObject({
        id: 'a_1',
        name: 'report.pdf',
        size: 12345,
        type: 'application/pdf',
        attachmentId: 'a_1',
      })
      expect((msg as { content: string }).content).toBe('summarise')
    })

    /* The expansion's label can say more than the name — here, why the read
       failed. That stays on the one surviving chip. */
    it('keeps the expansion label when it carries more than the name', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-7-user-0',
        message: {
          role: 'user',
          content: [
            { type: 'text', text: 'summarise' },
            {
              type: 'text',
              text: '<attached-file path="report.pdf" error="the pdf worker is not running" />',
            },
            fileBlock,
          ],
          timestamp: 1,
        },
      })
      expect(msg).toMatchObject({
        attachments: [
          {
            id: 'a_1',
            name: 'report.pdf (the pdf worker is not running)',
            attachmentId: 'a_1',
          },
        ],
      })
    })

    it('merges an image block with its file block, keeping the thumbnail', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-8-user-0',
        message: {
          role: 'user',
          content: [
            { type: 'text', text: 'what is this?' },
            {
              type: 'file',
              attachment_id: 'a_2',
              name: 'shot.png',
              mime: 'image/png',
              size: 4096,
            },
            { type: 'image', mime: 'image/png', data: 'AAAA' },
          ],
          timestamp: 1,
        },
      })
      expect(msg).toMatchObject({
        attachments: [
          {
            id: 'a_2',
            name: 'shot.png',
            size: 4096,
            type: 'image/png',
            dataUrl: 'data:image/png;base64,AAAA',
            attachmentId: 'a_2',
          },
        ],
      })
      expect((msg as { attachments: unknown[] }).attachments).toHaveLength(1)
    })

    /* Two pictures pair with their references by order: image blocks carry
       no name, and the send path writes both lists in attachment order. */
    it('pairs several images with their file blocks in order', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-9-user-0',
        message: {
          role: 'user',
          content: [
            { type: 'text', text: 'compare' },
            {
              type: 'file',
              attachment_id: 'a_3',
              name: 'before.png',
              mime: 'image/png',
              size: 1,
            },
            {
              type: 'file',
              attachment_id: 'a_4',
              name: 'after.jpg',
              mime: 'image/jpeg',
              size: 2,
            },
            { type: 'image', mime: 'image/png', data: 'BBBB' },
            { type: 'image', mime: 'image/jpeg', data: 'CCCC' },
          ],
          timestamp: 1,
        },
      })
      expect(msg).toMatchObject({
        attachments: [
          { name: 'before.png', dataUrl: 'data:image/png;base64,BBBB' },
          { name: 'after.jpg', dataUrl: 'data:image/jpeg;base64,CCCC' },
        ],
      })
    })

    /* A read with `include_image_data: false` leaves the picture's bytes out
       and names the stored original instead. The two blocks still fold into
       one chip, and that chip must carry the id to fetch by and no thumbnail
       to draw from — the renderer reads exactly that as "fetch on view". */
    it('merges an elided image with its file block into one lazy chip', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-11-user-0',
        message: {
          role: 'user',
          content: [
            { type: 'text', text: 'what is this?' },
            {
              type: 'file',
              attachment_id: 'a_5',
              name: 'shot.png',
              mime: 'image/png',
              size: 4096,
            },
            {
              type: 'image',
              mime: 'image/png',
              data: '',
              attachment_id: 'a_5',
            },
          ],
          timestamp: 1,
        },
      })
      const attachments = (msg as { attachments: Attachment[] }).attachments
      expect(attachments).toHaveLength(1)
      expect(attachments[0]).toMatchObject({
        id: 'a_5',
        name: 'shot.png',
        size: 4096,
        type: 'image/png',
        attachmentId: 'a_5',
      })
      expect(attachments[0]).not.toHaveProperty('dataUrl')
    })

    /* With ids on both sides the pairing no longer depends on order, so a
       transcript whose blocks were reordered still puts each thumbnail on
       the right chip. */
    it('pairs elided images with their file blocks by id, not by order', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-12-user-0',
        message: {
          role: 'user',
          content: [
            { type: 'text', text: 'compare' },
            {
              type: 'file',
              attachment_id: 'a_6',
              name: 'before.png',
              mime: 'image/png',
              size: 1,
            },
            {
              type: 'file',
              attachment_id: 'a_7',
              name: 'after.png',
              mime: 'image/png',
              size: 2,
            },
            {
              type: 'image',
              mime: 'image/png',
              data: 'AFTER',
              attachment_id: 'a_7',
            },
            {
              type: 'image',
              mime: 'image/png',
              data: '',
              attachment_id: 'a_6',
            },
          ],
          timestamp: 1,
        },
      })
      const attachments = (msg as { attachments: Attachment[] }).attachments
      expect(attachments).toHaveLength(2)
      expect(attachments[0]).toMatchObject({
        name: 'before.png',
        attachmentId: 'a_6',
      })
      expect(attachments[0]).not.toHaveProperty('dataUrl')
      expect(attachments[1]).toMatchObject({
        name: 'after.png',
        attachmentId: 'a_7',
        dataUrl: 'data:image/png;base64,AFTER',
      })
    })

    /* An older session-manager ignores `include_image_data` and answers with
       the bytes; a chip drawn from them must look exactly as it did before. */
    it('keeps the inline thumbnail when the worker still sends the bytes', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-13-user-0',
        message: {
          role: 'user',
          content: [
            {
              type: 'file',
              attachment_id: 'a_8',
              name: 'shot.png',
              mime: 'image/png',
              size: 4096,
            },
            {
              type: 'image',
              mime: 'image/png',
              data: 'AAAA',
              attachment_id: 'a_8',
            },
          ],
          timestamp: 1,
        },
      })
      expect(msg).toMatchObject({
        attachments: [
          {
            id: 'a_8',
            name: 'shot.png',
            attachmentId: 'a_8',
            dataUrl: 'data:image/png;base64,AAAA',
          },
        ],
      })
    })

    /* A transcript written before the store existed has no file blocks, and
       its chips must not change. */
    it('maps messages without file blocks exactly as before', () => {
      const [msg] = entrySegments({
        entry_id: 'msg-10-user-0',
        message: {
          role: 'user',
          content: [
            { type: 'text', text: 'look' },
            {
              type: 'text',
              text: '<attached-file path="notes.txt" size="7">\nabc\n</attached-file>',
            },
            { type: 'image', mime: 'image/png', data: 'AAAA' },
          ],
          timestamp: 1,
        },
      })
      expect(msg).toMatchObject({
        content: 'look',
        attachments: [
          {
            id: 'mention-notes.txt',
            name: 'notes.txt',
            size: 7,
            type: 'text/x-file-mention',
          },
          {
            id: 'image-1',
            name: 'image 1',
            type: 'image/png',
            dataUrl: 'data:image/png;base64,AAAA',
          },
        ],
      })
      for (const chip of (msg as { attachments: object[] }).attachments) {
        expect(chip).not.toHaveProperty('attachmentId')
      }
    })
  })

  it('keeps command blocks visible and collapses skill blocks into chips', () => {
    const commandBlock =
      '<command name="review-pr">\nThe entire prompt body.\n</command>'
    const skillBlock =
      '<skill id="coder/index">\nThe entire skill body.\n</skill>'
    const item: TranscriptItem = {
      entry_id: 'msg-4-user-0',
      message: {
        role: 'user',
        content: [
          { type: 'text', text: '/review-pr the auth changes' },
          { type: 'text', text: commandBlock },
          { type: 'text', text: skillBlock },
        ],
        timestamp: 1,
      },
    }
    const [msg] = entrySegments(item)
    expect(msg).toMatchObject({
      role: 'user',
      content: `/review-pr the auth changes${commandBlock}`,
      attachments: [
        {
          id: 'slash-/skill:coder/index',
          name: '/skill:coder/index',
          size: skillBlock.length,
          type: 'text/x-skill',
        },
      ],
    })
    expect((msg as { content: string }).content).toContain('entire prompt body')
    expect((msg as { content: string }).content).not.toContain(
      'entire skill body',
    )
  })

  it('marks only trusted notification user entries', () => {
    expect(
      entrySegments(userItem('e-1', 'normal', { notification: false }))[0],
    ).not.toHaveProperty('notification')
    expect(
      entrySegments(
        userItem('e-2', 'observer fired', { notification: true }),
      )[0],
    ).toMatchObject({ notification: true })
    expect(
      entrySegments(userItem('e_notify_sub_1', 'observer fired'))[0],
    ).toMatchObject({
      notification: true,
      observerId: 'sub_1',
    })
    expect(
      entrySegments(userItem('e_fire_sub_2_4', 'observer fired'))[0],
    ).toMatchObject({
      notification: true,
      observerId: 'sub_2',
    })
    expect(
      entrySegments(userItem('e_condfail_sub_3', 'delivery failed'))[0],
    ).toMatchObject({ notification: true, observerId: 'sub_3' })
    expect(
      entrySegments(
        userItem('opaque-id', 'observer fired', {
          notification: true,
          binding: 'sub_live',
        }),
      )[0],
    ).toMatchObject({ notification: true, observerId: 'sub_live' })
  })

  it('splits a reaction task from its appended event block', () => {
    // The exact format spawn.rs produces (single_event_task).
    const content =
      'Present the results.\n\n<event>\n```json\n{"session_id":"reviewer-1","status":"completed"}\n```\n</event>'
    for (const entryId of ['e_react_1', 'e_spawned_1']) {
      const [msg] = entrySegments(userItem(entryId, content))
      expect(msg).toMatchObject({
        reaction: true,
        content: 'Present the results.',
        reactionEvent: {
          label: 'event',
          json: JSON.stringify(
            { session_id: 'reviewer-1', status: 'completed' },
            null,
            2,
          ),
        },
      })
    }
  })

  it('splitReactionTask handles inputs, collapsed whitespace, and bad JSON', () => {
    // Join variant (gather_inputs_task).
    expect(
      splitReactionTask(
        'Combine.\n\n<inputs>\n```json\n{"a":1}\n```\n</inputs>',
      ),
    ).toEqual({
      task: 'Combine.',
      appendix: { label: 'inputs', json: '{\n  "a": 1\n}' },
    })
    // Whitespace collapsed onto one line (as rendered markdown re-serializes).
    expect(
      splitReactionTask('Do it. <event> ```json {"x":1} ``` </event>').appendix
        ?.label,
    ).toBe('event')
    // Invalid JSON stays raw instead of disappearing.
    expect(
      splitReactionTask('T\n\n<event>\n```json\nnot-json{\n```\n</event>')
        .appendix?.json,
    ).toBe('not-json{')
    // No appendix → untouched.
    expect(splitReactionTask('plain task')).toEqual({ task: 'plain task' })
  })

  it('marks react-fired task entries as reactions', () => {
    expect(
      entrySegments(userItem('e-1', 'do the thing', { reaction: true }))[0],
    ).toMatchObject({ reaction: true })
    expect(entrySegments(userItem('e_spawned_ab12', 'do it'))[0]).toMatchObject(
      {
        reaction: true,
      },
    )
    expect(
      entrySegments(userItem('e-2', 'typed by hand'))[0],
    ).not.toHaveProperty('reaction')
  })

  it('marks direct-spawn seed tasks (origin on events, prefix on reads)', () => {
    expect(
      entrySegments(userItem('e-1', 'build the report', { spawn: true }))[0],
    ).toMatchObject({ spawn: true })
    expect(
      entrySegments(userItem('e_spawn_ab12', 'build it'))[0],
    ).toMatchObject({ spawn: true })
    expect(
      entrySegments(userItem('e-2', 'typed by hand'))[0],
    ).not.toHaveProperty('spawn')
  })

  it('marks validation nudges (origin on events, nudge suffix on reads)', () => {
    expect(
      entrySegments(
        userItem('e-1', 'Not accepted: fix it', { validation: true }),
      )[0],
    ).toMatchObject({ validation: true })
    expect(
      entrySegments(userItem('e_t_ab12_nudge_2', 'VALIDATOR: only 4…'))[0],
    ).toMatchObject({ validation: true })
    expect(
      entrySegments(userItem('e-2', 'typed by hand'))[0],
    ).not.toHaveProperty('validation')
  })

  it('renders durable skill catalog updates as skill-index markers', () => {
    const content = [
      'The available skills have changed. This list supersedes the previous',
      'available skills list.',
      '<available_skills>',
      'A `<skill id="...">` block is already loaded; follow it directly.',
      '- **console** — The iii web console.',
      '- **console/injectable-ui** — Build worker UI &lt;at runtime&gt;.',
      '</available_skills>',
    ].join('\n')

    for (const item of [
      userItem('opaque-id', content, { skill_update: true }),
      userItem('e_t_123_skills_7', content),
    ]) {
      expect(entrySegments(item)[0]).toMatchObject({
        role: 'system',
        kind: 'skills',
        tone: 'info',
        content,
        skills: {
          available: true,
          entries: [
            { id: 'console', description: 'The iii web console.' },
            {
              id: 'console/injectable-ui',
              description: 'Build worker UI <at runtime>.',
            },
          ],
        },
      })
    }
    expect(entrySegments(userItem('ordinary-id', content))[0].role).toBe('user')
  })

  it('marks withdrawn skill guidance as a warning skill-index marker', () => {
    const content =
      'Skill guidance is no longer available. Do not use any previously listed skill.'
    expect(
      entrySegments(userItem('e_t_123_skills_8', content))[0],
    ).toMatchObject({
      role: 'system',
      kind: 'skills',
      tone: 'warn',
      skills: { available: false, entries: [] },
    })
  })

  it('keeps an unrecognised skill update as a plain notice', () => {
    const content = 'The available skills have changed.'
    expect(
      entrySegments(userItem('e_t_123_skills_9', content))[0],
    ).toMatchObject({ role: 'system', kind: 'notice', tone: 'info', content })
  })

  it('hides the machine-authored transient recovery prompt', () => {
    expect(
      entrySegments(
        userItem(
          'e_t-1_transient_resume_1',
          'Resume from the previous partial response',
        ),
      ),
    ).toEqual([])
  })

  it('splits an assistant entry into thought/text/function-call segments by block', () => {
    const segments = entrySegments(
      assistantItem('e-a', [
        { type: 'thinking', text: 'pondering' },
        { type: 'text', text: 'the answer' },
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'agent_call',
          arguments: {
            function: 'shell::run',
            description: 'Listing project files',
            payload: { command: 'ls' },
          },
        },
      ]),
      'sess-1',
    )
    expect(segments.map((s) => [s.id, s.role])).toEqual([
      ['e-a:0', 'thought'],
      ['e-a:1', 'assistant'],
      ['e-a:2', 'function-call'],
    ])
    expect(segments[2]).toMatchObject({
      functionId: 'shell::run',
      description: 'Listing project files',
      input: { command: 'ls' },
      functionCallId: 'fc-1',
      sessionId: 'sess-1',
    })
  })

  it('skips a thinking block with empty text', () => {
    const segments = entrySegments(
      assistantItem('e-a', [
        { type: 'thinking', text: '' },
        { type: 'text', text: 'the answer' },
      ]),
      'sess-1',
    )
    expect(segments.map((s) => [s.id, s.role])).toEqual([
      ['e-a:1', 'assistant'],
    ])
  })

  it('unwraps an agent_trigger call recorded before 0.26', () => {
    const [call] = entrySegments(
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'agent_trigger',
          arguments: {
            function: 'shell::run',
            payload: { command: 'ls' },
          },
        },
      ]),
      'sess-1',
    )
    expect(call).toMatchObject({
      functionId: 'shell::run',
      input: { command: 'ls' },
    })
  })

  it('an agent_call with its arguments beside function shows them', () => {
    const calls = [
      { path: 'a', all: true },
      { payload: '{"path":"a"}' },
      { payload: null, path: 'a' },
    ].map(
      (args, i) =>
        ({
          type: 'function_call',
          id: `fc-${i}`,
          function_id: 'agent_call',
          arguments: {
            function: 'notes::update',
            description: 'Update note a',
            namespace: 'laptop',
            ...args,
          },
        }) as const,
    )
    const rows = entrySegments(assistantItem('e-a', calls), 'sess-1')
    expect(rows.map((row) => (row as FunctionCallMessage).input)).toEqual([
      { path: 'a', all: true },
      { path: 'a' },
      {},
    ])
    expect(rows[0]).toMatchObject({
      functionId: 'notes::update',
      description: 'Update note a',
    })
  })

  // Before the harness recorded a direct call as the `agent_call` it ran as,
  // the transcript kept the wrapper's arguments under the target's name.
  it('reads a direct call with the wrapper arguments as its envelope', () => {
    const [call, plain] = entrySegments(
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'coder::read-file',
          arguments: {
            description: 'Reading the config',
            payload: '{"paths":["a.txt"]}',
          },
        },
        {
          type: 'function_call',
          id: 'fc-2',
          function_id: 'state::get',
          arguments: { payload: { scope: 's', key: 'k' } },
        },
      ]),
      'sess-1',
    )
    expect(call).toMatchObject({
      functionId: 'coder::read-file',
      description: 'Reading the config',
      input: { paths: ['a.txt'] },
      functionCallId: 'fc-1',
    })
    expect((call as FunctionCallMessage).unresolvedTarget).toBeUndefined()
    expect(plain).toMatchObject({
      functionId: 'state::get',
      input: { scope: 's', key: 'k' },
    })
    expect((plain as FunctionCallMessage).description).toBeUndefined()
  })

  // The harness plans its own functions as themselves: their arguments are
  // theirs, whatever their shape.
  it("keeps the harness's own calls as written", () => {
    const args = { description: 'Plan', payload: { items: [] } }
    const [call] = entrySegments(
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'harness::todo',
          arguments: args,
        },
      ]),
    )
    expect(call).toMatchObject({ functionId: 'harness::todo', input: args })
    expect((call as FunctionCallMessage).description).toBeUndefined()
  })

  it("keeps a real function's own description and arguments", () => {
    const args = { name: 'review', description: 'A skill that reviews' }
    const [call] = entrySegments(
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'directory::skills::create',
          arguments: args,
        },
      ]),
    )
    expect(call).toMatchObject({
      functionId: 'directory::skills::create',
      input: args,
    })
    expect((call as FunctionCallMessage).description).toBeUndefined()
  })

  // The harness refused the call (its payload text is no single object), so
  // the card shows what the model wrote, as the refusal quotes it.
  it('shows a direct call the harness refused as written', () => {
    const args = { description: 'Reading', payload: '{"paths":["a"]}} x' }
    const [call] = entrySegments(
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'coder::read-file',
          arguments: args,
        },
      ]),
    )
    expect(call).toMatchObject({ functionId: 'coder::read-file', input: args })
    expect((call as FunctionCallMessage).description).toBeUndefined()
  })

  it('reads the bank of each recalled memory from the hook annotations', () => {
    const item = {
      ...assistantItem('e-a', [{ type: 'text', text: 'hi' }]),
      origin: {
        memory_bank: 'workers-abc123',
        memory_recalled: 2,
        memory_ids: ['fp1', 'fp2'],
        memory_banks: ['workers-abc123', 'main'],
      },
    }
    const [reply] = entrySegments(item, 'sess-1')
    expect(reply).toMatchObject({
      memory: {
        bank: 'workers-abc123',
        memoryIds: ['fp1', 'fp2'],
        memoryBanks: ['workers-abc123', 'main'],
      },
    })
    // Recorded before the annotation: the chip falls back to `bank`.
    const { memory_banks: _, ...older } = item.origin
    const [old] = entrySegments({ ...item, origin: older }, 'sess-1')
    expect(old).toMatchObject({ memory: { memoryBanks: [] } })
  })

  it('renders nothing for an empty assistant placeholder', () => {
    expect(entrySegments(assistantItem('e-a', []))).toEqual([])
  })

  // Mid-stream, the harness exposes the router's bounded identity preview
  // beside the raw tail. The row can render the action before valid JSON has
  // reached the closing delimiters without parsing JSON in the harness.
  it('surfaces partial wrapper identity while args form', () => {
    const withTarget = entrySegments(
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'agent_call',
          arguments: {
            function: 'state::se',
            description: 'Updating arti',
            _partial: true,
            _streaming: '"payload":{"value":"grow',
          },
        },
      ]),
    )[0]
    expect(withTarget).toMatchObject({
      functionId: 'state::se',
      description: 'Updating arti',
      input: { _streaming: '"payload":{"value":"grow' },
    })
    expect(withTarget).not.toMatchObject({ unresolvedTarget: true })

    const noTarget = entrySegments(
      assistantItem('e-b', [
        {
          type: 'function_call',
          id: 'fc-2',
          function_id: 'agent_call',
          arguments: { _streaming: '{"fun' },
        },
      ]),
    )[0]
    expect(noTarget).toMatchObject({
      unresolvedTarget: true,
      input: { _streaming: '{"fun' },
    })
  })

  it('maps a compaction custom entry to the compaction marker', () => {
    const [marker] = entrySegments({
      entry_id: 'e-c',
      custom: {
        custom_type: 'compaction',
        data: { summary: 'older turns', tokens_before: 1200, timestamp: 9 },
      },
    })
    expect(marker).toMatchObject({
      id: 'e-c',
      role: 'system',
      kind: 'compaction',
      summaryText: 'older turns',
      tokensBefore: 1200,
    })
  })

  // chat-projects §3.3.5 (contract C): the record says what fired it.
  it.each([
    [
      'auto',
      {
        trigger: 'auto',
        threshold_tokens: 160_000,
        rule: { scope: 'project', project_id: 'p', project_name: 'acme-web' },
        context_before: 161_000,
        context_after: 34_000,
      },
      'Auto-compacted at 160k · 161k → 34k tokens · acme-web rule',
    ],
    [
      'inline',
      {
        trigger: 'inline',
        threshold_tokens: 160_000,
        rule: { scope: 'global' },
        context_before: 183_000,
        context_after: 31_000,
      },
      'Auto-compacted during the turn at 160k · 183k → 31k tokens · global rule',
    ],
    [
      'limit',
      { trigger: 'limit', context_before: 116_000, context_after: 30_000 },
      "Compacted at the model's limit · 116k → 30k tokens",
    ],
  ])('writes the %s marker from the record', (trigger, fields, text) => {
    const [marker] = entrySegments({
      entry_id: `e-${trigger}`,
      custom: {
        custom_type: 'compaction',
        data: {
          summary: 'older turns',
          tokens_before: 161_000,
          source: 'auto',
          timestamp: 9,
          ...fields,
        },
      },
    })
    expect(marker).toMatchObject({
      role: 'system',
      kind: 'compaction',
      content: text,
      summaryText: 'older turns',
      compaction: { trigger },
    })
  })

  it('keeps /compact and an older record as they read today', () => {
    for (const data of [
      {
        summary: 's',
        tokens_before: 1200,
        trigger: 'command',
        source: 'command',
      },
      { summary: 's', tokens_before: 1200 },
    ]) {
      const [marker] = entrySegments({
        entry_id: 'e-c',
        custom: { custom_type: 'compaction', data },
      })
      expect(marker).toMatchObject({
        kind: 'compaction',
        content: 'compacted 1,200 tokens',
      })
      expect(marker).not.toHaveProperty('compaction')
    }
  })

  it('maps a called reaction outcome as info, never the failed fallback', () => {
    const [notice] = entrySegments({
      entry_id: 'e-r',
      custom: {
        custom_type: 'reaction',
        data: { status: 'called', summary: 'Reaction dispatched fp::pipe.' },
      },
    })
    expect(notice).toMatchObject({
      id: 'e-r',
      role: 'system',
      kind: 'notice',
      content: 'reaction called — Reaction dispatched fp::pipe.',
      tone: 'info',
    })
  })

  it('maps role:custom read-back messages through the same typed dispatch', () => {
    // The exact `session::messages` wire shape: kind:custom entries come back
    // as a `role: 'custom'` MESSAGE (custom_type + details), not `item.custom`.
    const [err] = entrySegments({
      entry_id: 'e_t_faa6_error',
      message: {
        role: 'custom',
        custom_type: 'error',
        content: [],
        details: {
          reason:
            'remote error (router/provider_unavailable): provider zai unavailable',
        },
        timestamp: 9,
      },
    })
    expect(err).toMatchObject({
      role: 'system',
      tone: 'error',
      content: 'The response could not be completed.',
      technicalDetails: {
        detail:
          'remote error (router/provider_unavailable): provider zai unavailable',
      },
      createdAt: 9,
    })
    const [fired] = entrySegments({
      entry_id: 'e_obsfired_obs_9',
      message: {
        role: 'custom',
        custom_type: 'observer_fired',
        content: [],
        details: {
          observer_id: 'obs_9',
          target: 'spawn',
          once: true,
          retired: true,
          fired_at: 4,
        },
        timestamp: 4,
      },
    })
    expect(fired).toMatchObject({ role: 'system', kind: 'observer-fired' })
    // Unknown custom types still fall back to their display text.
    const [note] = entrySegments({
      entry_id: 'e-x',
      message: {
        role: 'custom',
        custom_type: 'someother',
        content: [],
        display: 'hello from a worker',
        timestamp: 5,
      },
    })
    expect(note).toMatchObject({
      role: 'system',
      content: 'hello from a worker',
    })
  })

  it('renders a model_notice as a quiet note row with the text behind it', () => {
    const live = entrySegments({
      entry_id: 'e_t1_notice_0',
      custom: {
        custom_type: 'model_notice',
        data: {
          text: 'fs::read no longer matches its preloaded contract.',
          kind: 'preloaded-stale',
        },
      },
    })
    const readBack = entrySegments({
      entry_id: 'e_t1_notice_0',
      message: {
        role: 'custom',
        custom_type: 'model_notice',
        content: [],
        details: {
          text: 'fs::read no longer matches its preloaded contract.',
          kind: 'preloaded-stale',
        },
        timestamp: 7,
      },
    })
    for (const [notice] of [live, readBack]) {
      expect(notice).toMatchObject({
        id: 'e_t1_notice_0',
        role: 'system',
        kind: 'model-note',
        tone: 'info',
        content: 'Note to the model — preloaded stale',
        note: {
          label: 'preloaded stale',
          text: 'fs::read no longer matches its preloaded contract.',
        },
      })
    }
    expect(readBack[0]?.createdAt).toBe(7)
    const [plain] = entrySegments({
      entry_id: 'e-n',
      custom: { custom_type: 'model_notice', data: { text: 'hi' } },
    })
    expect(plain).toMatchObject({ content: 'Note to the model' })
    expect(
      entrySegments({
        entry_id: 'e-empty',
        custom: { custom_type: 'model_notice', data: {} },
      }),
    ).toEqual([])
  })

  it('names a hook note by its wrapper tag', () => {
    const [memory] = entrySegments({
      entry_id: 'e-m',
      custom: {
        custom_type: 'model_notice',
        data: { text: '<memory bank="m">likes tea</memory>', kind: 'hook' },
      },
    })
    expect(memory).toMatchObject({
      kind: 'model-note',
      content: 'Note to the model — memory',
      note: { label: 'memory' },
    })
    // Not a recall the worker writes: the row keeps the raw text only.
    expect(memory).not.toHaveProperty(['note', 'memory'])
  })

  it('reads a memory recall into its memories', () => {
    const [recall] = entrySegments({
      entry_id: 'e-r',
      custom: {
        custom_type: 'model_notice',
        data: {
          kind: 'hook',
          text: '<memory bank="m">\nRelevant remembered memories ("the user" is the person you are talking to; recalled 2026-11-23 Monday; each dated when last stated; verify anything surprising):\n- likes tea (2026-11-20)\n</memory>',
        },
      },
    })
    expect(recall).toMatchObject({
      note: {
        label: 'memory',
        memory: {
          bank: 'm',
          recalled: '2026-11-23 Monday',
          memories: [{ text: 'likes tea', date: '2026-11-20' }],
        },
      },
    })
  })

  it('hides the mention index and reads a mentions note as its mentions', () => {
    expect(
      entrySegments({
        entry_id: 'e-p',
        custom: {
          custom_type: 'model_notice',
          data: {
            kind: 'hook',
            text: '<mention_providers>\nItems you can reference…\n- @kanban — Tickets\n</mention_providers>',
          },
        },
      }),
    ).toEqual([])

    const text = [
      '<mentions>',
      "Items the user's message references, resolved by the workers that own them.",
      '- @session(id="s_1") — Chat session "hello" (s_1) · status: done',
      '  details: session::get {"session_id":"s_1"}',
      '- @kanban(id="gone") — not found: the kanban worker knows no such id',
      '</mentions>',
    ].join('\n')
    const [note] = entrySegments({
      entry_id: 'e-n',
      custom: { custom_type: 'model_notice', data: { kind: 'hook', text } },
    })
    expect(note).toMatchObject({
      kind: 'model-note',
      content: 'Mentions resolved for the model',
      note: {
        label: 'mentions',
        text,
        mentions: [
          {
            name: 'session',
            id: 's_1',
            status: 'resolved',
            summary: 'Chat session "hello" (s_1) · status: done',
            details: 'session::get {"session_id":"s_1"}',
          },
          {
            name: 'kanban',
            id: 'gone',
            status: 'not-found',
            summary: 'not found: the kanban worker knows no such id',
          },
        ],
      },
    })
  })

  it('hides the registry-changed model_notice from the chat', () => {
    expect(
      entrySegments({
        entry_id: 'e_t1_notice_0',
        custom: {
          custom_type: 'model_notice',
          data: {
            text: 'NOTE: the function registry changed.',
            kind: 'registry-changed',
          },
        },
      }),
    ).toEqual([])
  })

  it('never renders harness bookkeeping custom entries', () => {
    for (const custom_type of ['message_order', 'runtime_context']) {
      expect(
        entrySegments({
          entry_id: `e-${custom_type}`,
          custom: { custom_type, data: { order: ['e1'] } },
        }),
      ).toEqual([])
      // Read-backs would otherwise fall back to their display text.
      expect(
        entrySegments({
          entry_id: `e-${custom_type}`,
          message: {
            role: 'custom',
            custom_type,
            content: [],
            display: 'bookkeeping',
            timestamp: 1,
          },
        }),
      ).toEqual([])
    }
  })

  it('maps harness error/notice custom entries to visible system notices', () => {
    const [err] = entrySegments({
      entry_id: 'e_t1_error',
      custom: {
        custom_type: 'error',
        data: { reason: 'provider zai unavailable' },
      },
    })
    expect(err).toMatchObject({
      role: 'system',
      kind: 'turn-failure',
      tone: 'error',
      content: 'The response could not be completed.',
      failure: { summary: 'The response could not be completed.' },
      technicalDetails: { detail: 'provider zai unavailable' },
    })
    const [notice] = entrySegments({
      entry_id: 'e_t1_max_turns',
      custom: {
        custom_type: 'notice',
        data: { reason: 'max_turns', message: 'max_turns (8) reached' },
      },
    })
    expect(notice).toMatchObject({
      role: 'system',
      tone: 'info',
      content: 'max_turns (8) reached',
    })
  })

  it('lets a notice raise its own tone (a failed compaction warns)', () => {
    const [failed] = entrySegments({
      entry_id: 'e_cmp_1_outcome',
      custom: {
        custom_type: 'notice',
        data: {
          reason: 'compaction_failed',
          message: 'compaction failed — the summariser timed out',
          tone: 'warn',
        },
      },
    })
    expect(failed).toMatchObject({
      tone: 'warn',
      content: 'compaction failed — the summariser timed out',
    })
    const [odd] = entrySegments({
      entry_id: 'e_x',
      custom: { custom_type: 'notice', data: { message: 'm', tone: 'loud' } },
    })
    expect(odd).toMatchObject({ tone: 'info' })
  })

  it('maps an observer_fired custom entry to a turn-less notice carrying its record', () => {
    const [notice] = entrySegments({
      entry_id: 'e_obsfired_obs_1',
      custom: {
        custom_type: 'observer_fired',
        data: {
          observer_id: 'obs_1',
          target: 'spawn',
          model: 'claude-sonnet-4-6',
          once: true,
          retired: true,
          scope: 'cache-repl-pipeline',
          key: 'facts',
          payload: { event: { db: 'primary', op: 'update' } },
          fired_at: 42,
        },
      },
    })
    expect(notice).toMatchObject({
      id: 'e_obsfired_obs_1',
      role: 'system',
      kind: 'observer-fired',
      createdAt: 42,
      observer: {
        observer_id: 'obs_1',
        target: 'spawn',
        retired: true,
        payload: { event: { db: 'primary', op: 'update' } },
      },
    })
    expect((notice as { content: string }).content).toBe(
      'cache-repl-pipeline/facts · spawned claude-sonnet-4-6 · once consumed',
    )
  })

  it('reads a trigger_fired entry written before 0.26 as an observer record', () => {
    const [notice] = entrySegments({
      entry_id: 'e_trigfired_sub_1_1',
      custom: {
        custom_type: 'trigger_fired',
        data: {
          subscription_id: 'sub_1',
          trigger_id: 't-1',
          trigger_type: 'cron',
          config: { expression: '0 0 9 * * * *' },
          target: 'harness::send',
          once: false,
          retired: false,
          fired_at: 42,
        },
      },
    })
    expect(notice).toMatchObject({
      kind: 'observer-fired',
      observer: {
        observer_id: 'sub_1',
        function_id: 'cron::on-tick',
        args: { expression: '0 0 9 * * * *' },
      },
    })
    expect((notice as { content: string }).content).toBe(
      'cron::on-tick · notified this chat',
    )
  })

  it('observerFiredSummary reads spawn and notify targets', () => {
    expect(
      observerFiredSummary({
        observer_id: 's',
        target: 'spawn',
        model: 'claude-sonnet-5',
        once: false,
        retired: false,
        fired_at: 0,
      }),
    ).toBe('observer · spawned claude-sonnet-5')
    expect(
      observerFiredSummary({
        observer_id: 's',
        target: 'notify',
        label: 'ping',
        once: true,
        retired: true,
        fired_at: 0,
      }),
    ).toBe('ping · notified this chat · once consumed')
  })

  it('does not invent delivery for lifecycle-only or skipped records', () => {
    expect(
      observerFiredSummary({
        observer_id: 's',
        target: 'state::set',
        label: 'cleanup',
        once: false,
        retired: true,
        outcome: 'unregistered',
        retirement_reason: 'unregistered',
        fired_at: 0,
      }),
    ).toBe('cleanup · observer manually removed')
    expect(
      observerFiredSummary({
        observer_id: 's',
        target: 'state::set',
        label: 'guarded',
        once: false,
        retired: false,
        outcome: 'skipped',
        fired_at: 0,
      }),
    ).toBe('guarded · delivery skipped')
  })

  it('uses the observed function when no label or state key exists', () => {
    expect(
      observerFiredSummary({
        observer_id: 's',
        function_id: 'cron::on-tick',
        target: 'harness::send',
        once: false,
        retired: false,
        outcome: 'delivered',
        fired_at: 0,
      }),
    ).toBe('cron::on-tick · notified this chat')
  })

  it('prefers registration action as the fired event summary', () => {
    expect(
      observerFiredSummary({
        observer_id: 's',
        function_id: 'session::on-message-added',
        target: 'harness::send',
        label: 'explorer-messages',
        action: 'new Explorer message received',
        once: false,
        retired: false,
        outcome: 'delivered',
        fired_at: 0,
      }),
    ).toBe('new Explorer message received · notified this chat')
  })

  it('renders a persisted failure with partial-output and recovery context', () => {
    const [notice] = entrySegments({
      entry_id: 'e-t-1-error',
      custom: {
        custom_type: 'error',
        data: {
          status: 'error',
          code: 'llm.transient',
          class: 'llm.transient',
          summary: 'The response was interrupted.',
          detail: 'stream ended without a terminal frame',
          provider: 'zai',
          model: 'glm-5',
          next_actions: ['Try again in a moment.', '', 42],
          partial_result_available: true,
          recovery: { attempted: 1, max_attempts: 1, outcome: 'exhausted' },
          timestamp: 42,
        },
      },
    })
    expect(notice).toMatchObject({
      id: 'e-t-1-error',
      role: 'system',
      tone: 'error',
      createdAt: 42,
    })
    if (notice.role !== 'system') throw new Error('expected a system notice')
    expect(notice.content).toBe(
      'The response was interrupted. A partial response was preserved in this conversation and may be incomplete. Automatic recovery stopped after 1 of 1 attempts.',
    )
    expect(notice.content).not.toContain('llm.transient')
    expect(notice.content).not.toContain('terminal frame')
    expect(notice.nextActions).toEqual(['Try again in a moment.'])
    expect(notice.technicalDetails).toEqual({
      code: 'llm.transient',
      class: 'llm.transient',
      detail: 'stream ended without a terminal frame',
      provider: 'zai',
      model: 'glm-5',
    })
    expect(notice.kind).toBe('turn-failure')
    expect(notice.failure).toMatchObject({
      summary: 'The response was interrupted.',
      partialResultAvailable: true,
      recoveryAttempted: 1,
      recoveryMaxAttempts: 1,
    })
  })

  it('keeps permanent provider diagnostics out of the primary copy', () => {
    const [notice] = entrySegments({
      entry_id: 'e-permanent-error',
      custom: {
        custom_type: 'error',
        data: {
          status: 'error',
          summary: 'The provider rejected this request.',
          next_actions: [
            'Review the selected model and provider settings, then try again.',
          ],
          code: 'llm.permanent',
          class: 'llm.permanent',
          detail: 'openai responses: credit balance exhausted',
        },
      },
    })
    expect(notice).toMatchObject({
      content: 'The provider rejected this request.',
      nextActions: [
        'Review the selected model and provider settings, then try again.',
      ],
      technicalDetails: {
        code: 'llm.permanent',
        class: 'llm.permanent',
        detail: 'openai responses: credit balance exhausted',
      },
    })
  })

  it('renders recovery and blocked reaction lifecycle entries', () => {
    expect(
      entrySegments({
        entry_id: 'e-recovery',
        custom: {
          custom_type: 'recovery',
          data: { status: 'recovering', summary: 'resuming (1/1)' },
        },
      })[0],
    ).toMatchObject({ tone: 'warn', content: 'resuming (1/1)' })

    expect(
      entrySegments({
        entry_id: 'e-reaction',
        custom: {
          custom_type: 'reaction',
          data: { status: 'blocked', summary: 'facts stage failed' },
        },
      })[0],
    ).toMatchObject({
      tone: 'error',
      content: 'reaction blocked — facts stage failed',
    })
  })

  it('flags an agent_call whose target is not resolvable yet', () => {
    // Providers degrade partial/streaming JSON arguments to `{}`, so the
    // wrapped target function is unknown until the stream finishes.
    const [seg] = entrySegments(
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'agent_call',
          arguments: {},
        },
      ]),
    )
    expect(seg).toMatchObject({
      role: 'function-call',
      functionId: 'agent_call',
      unresolvedTarget: true,
    })
    // A resolvable wrapper carries no flag.
    const [resolved] = entrySegments(
      assistantItem('e-b', [
        {
          type: 'function_call',
          id: 'fc-2',
          function_id: 'agent_call',
          arguments: { function: 'shell::run', payload: {} },
        },
      ]),
    )
    expect(resolved).toMatchObject({
      functionId: 'shell::run',
      unresolvedTarget: undefined,
    })
  })

  it('maps a harness_switch entry to a divider naming both harnesses, live or read back', () => {
    const [divider] = entrySegments({
      entry_id: 'e_sw_1',
      custom: {
        custom_type: 'harness_switch',
        data: { from: 'codex', to: 'claude-code' },
      },
    })
    expect(divider).toMatchObject({
      id: 'e_sw_1',
      role: 'system',
      kind: 'harness-switch',
      content: 'Switched from codex to claude-code',
      harnessSwitch: { from: 'codex', to: 'claude-code' },
    })
    const [readBack] = entrySegments({
      entry_id: 'e_sw_1',
      message: {
        role: 'custom',
        custom_type: 'harness_switch',
        content: [],
        details: { from: 'codex', to: 'claude-code' },
        timestamp: 9,
      },
    })
    expect(readBack).toMatchObject({ kind: 'harness-switch', createdAt: 9 })
    expect(
      entrySegments({
        entry_id: 'e_sw_2',
        custom: { custom_type: 'harness_switch', data: { to: 'claude-code' } },
      }),
    ).toEqual([])
  })
})

/* An ACP agent's reply can carry pictures between its text (chat-media-composer
   §1.1, §1.6): each follows the prose it came after, in order. */
describe('entrySegments · reply pictures', () => {
  const picture = (id: string, data = '') => ({
    type: 'image' as const,
    mime: 'image/png',
    data,
    attachment_id: id,
  })

  it('builds a data: url only for PNG, JPEG, GIF and WebP bytes', () => {
    expect(
      imageBlockAttachment({ mime: 'image/WEBP', data: 'AAAA' }, 1).dataUrl,
    ).toBe('data:image/WEBP;base64,AAAA')
    for (const mime of ['image/svg+xml', 'text/html', 'image/heic']) {
      expect(
        imageBlockAttachment({ mime, data: 'PHN2Zy8+' }, 1).dataUrl,
      ).toBeUndefined()
    }
  })

  it('puts a picture under the prose it came after, and the text after it in a segment of its own', () => {
    const segments = entrySegments(
      assistantItem('e_r', [
        { type: 'text', text: 'Here is the p95:' },
        picture('a_1'),
        { type: 'text', text: 'The spike is the retry burst.' },
      ]),
    )
    expect(segments).toMatchObject([
      {
        id: 'e_r:0',
        role: 'assistant',
        content: 'Here is the p95:',
        pictures: [
          {
            id: 'a_1',
            name: 'image 1',
            type: 'image/png',
            attachmentId: 'a_1',
            size: 0,
          },
        ],
      },
      {
        id: 'e_r:2',
        role: 'assistant',
        content: 'The spike is the retry burst.',
      },
    ])
    // Read without its bytes: the picture fetches them by id.
    const [first] = segments as Array<{ pictures?: Attachment[] }>
    expect(first.pictures?.[0].dataUrl).toBeUndefined()
  })

  it('keeps the bytes a full read carried', () => {
    const [segment] = entrySegments(
      assistantItem('e_r', [
        { type: 'text', text: 'A' },
        picture('a_1', 'QUJD'),
      ]),
    )
    expect(segment).toMatchObject({
      pictures: [{ dataUrl: 'data:image/png;base64,QUJD', size: 3 }],
    })
  })

  it('gives a picture that opens the reply, or follows a call, a segment of its own', () => {
    const segments = entrySegments(
      assistantItem(
        'e_r',
        [
          picture('a_1'),
          { type: 'text', text: 'Let me read the screen.' },
          {
            type: 'function_call',
            id: 'c1',
            function_id: 'agent::read',
            arguments: {},
          },
          picture('a_2'),
        ],
        'function_call',
      ),
      's1',
    )
    expect(
      segments.map((m) => [
        m.role,
        m.role === 'assistant' ? m.content : '',
        m.role === 'assistant' ? (m.pictures ?? []).map((p) => p.id) : [],
      ]),
    ).toEqual([
      ['assistant', '', ['a_1']],
      ['assistant', 'Let me read the screen.', []],
      ['function-call', '', []],
      ['assistant', '', ['a_2']],
    ])
  })

  it('numbers the pictures of one reply', () => {
    const [segment] = entrySegments(
      assistantItem('e_r', [
        { type: 'text', text: 'Two shots:' },
        { type: 'image', mime: 'image/jpeg', data: 'QUJD' },
        { type: 'image', mime: 'image/png', data: 'REVG' },
      ]),
    )
    expect(segment).toMatchObject({
      pictures: [
        { id: 'image-1', name: 'image 1', type: 'image/jpeg' },
        { id: 'image-2', name: 'image 2', type: 'image/png' },
      ],
    })
  })
})

// Live entry events arrive in any order; the parent chain is the stored one.
describe('inChainOrder', () => {
  const notice = (entryId: string, parentId: string): TranscriptItem => ({
    entry_id: entryId,
    parent_id: parentId,
    custom: { custom_type: 'notice', data: { message: entryId } },
  })
  const deliver = (messages: Message[], items: TranscriptItem[]) => {
    const parents = new Map<string, string>()
    return items.reduce((held, item) => {
      if (item.parent_id) parents.set(item.entry_id, item.parent_id)
      return inChainOrder(applyEntryUpsert(held, item), item.entry_id, parents)
    }, messages)
  }
  const ids = (messages: Message[]) => messages.map((m) => m.id)
  const permutations = <T>(list: T[]): T[][] =>
    list.length < 2
      ? [list]
      : list.flatMap((head, i) =>
          permutations(list.filter((_, j) => j !== i)).map((rest) => [
            head,
            ...rest,
          ]),
        )

  it('restores the stored order from every arrival order', () => {
    const chain: TranscriptItem[] = [
      notice('a', 'user'),
      {
        ...assistantItem('b', [
          { type: 'text', text: 'running' },
          {
            type: 'function_call',
            id: 'fc',
            function_id: 'shell::run',
            arguments: {},
          },
        ]),
        parent_id: 'a',
      },
      // A result has no row of its own: the chain runs through it.
      { ...resultItem('r', 'fc', 'ok'), parent_id: 'b' },
      notice('c', 'r'),
      notice('d', 'c'),
    ]
    const start = transcriptToMessages([userItem('user', 'go')])
    const stored = ids(deliver(start, chain))
    expect(stored).toEqual(['user', 'a', 'b:0', 'b:1', 'c', 'd'])
    for (const arrival of permutations(chain)) {
      expect(
        ids(deliver(start, arrival)),
        arrival.map((i) => i.entry_id).join(),
      ).toEqual(stored)
    }
  })

  it('puts a late entry before its child and leaves newer local rows last', () => {
    const local: Message = {
      id: 'e_idem_next',
      role: 'user',
      content: 'next',
      createdAt: 0,
    }
    const held = [
      ...deliver(transcriptToMessages([userItem('user', 'go')]), [
        notice('empty', 'hook'),
      ]),
      local,
    ]
    const parents = new Map([
      ['empty', 'hook'],
      ['hook', 'user'],
    ])
    const next = inChainOrder(
      applyEntryUpsert(held, notice('hook', 'user')),
      'hook',
      parents,
    )
    expect(ids(next)).toEqual(['user', 'hook', 'empty', 'e_idem_next'])
  })

  it('moves an optimistic message after the entry it was stored behind', () => {
    const start = transcriptToMessages([
      userItem('user', 'go'),
      userItem('e_idem_next', 'next'),
    ])
    const next = deliver(start, [
      notice('empty', 'user'),
      { ...userItem('e_idem_next', 'next'), parent_id: 'empty' },
    ])
    expect(ids(next)).toEqual(['user', 'empty', 'e_idem_next'])
  })
})

describe('applyEntryUpsert', () => {
  // `/compact` never becomes a user message: the harness writes its start
  // notice under the send's entry id, so the sender's optimistic command row
  // turns into the notice every other device shows.
  it('turns the optimistic /compact row into the harness start notice', () => {
    const optimistic: Message = {
      id: 'e_idem_msg-1',
      role: 'user',
      content: '/compact',
      command: true,
      createdAt: 0,
    }
    const next = applyEntryUpsert([optimistic], {
      entry_id: 'e_idem_msg-1',
      custom: {
        custom_type: 'notice',
        data: {
          reason: 'compacting',
          message: 'compacting the conversation…',
          tone: 'info',
        },
      },
    })
    expect(next).toHaveLength(1)
    expect(next[0]).toMatchObject({
      id: 'e_idem_msg-1',
      role: 'system',
      content: 'compacting the conversation…',
    })
  })

  it('replaces the optimistic user message in place (predicted entry id)', () => {
    const optimistic: Message = {
      id: 'msg-1-user-0',
      role: 'user',
      content: 'hello',
      attachments: [{ id: 'a1', name: 'f.txt', size: 1, type: 'text/plain' }],
      createdAt: 0,
    }
    const next = applyEntryUpsert(
      [optimistic],
      userItem('msg-1-user-0', 'hello'),
    )
    expect(next).toHaveLength(1)
    expect(next[0]).toMatchObject({ id: 'msg-1-user-0', content: 'hello' })
    expect((next[0] as { attachments?: unknown[] }).attachments).toHaveLength(1)
  })

  it("re-derives an entry's segments wholesale on update (streamed snapshots)", () => {
    let messages = applyEntryUpsert(
      [],
      assistantItem('e-a', [{ type: 'text', text: 'par' }]),
    )
    messages = applyEntryUpsert(
      messages,
      assistantItem('e-a', [{ type: 'text', text: 'partial reply' }]),
    )
    expect(messages).toHaveLength(1)
    expect(messages[0]).toMatchObject({ id: 'e-a:0', content: 'partial reply' })
  })

  it('keeps entry order when replacing a mid-path entry', () => {
    let messages = transcriptToMessages([
      userItem('e-u', 'hi'),
      assistantItem('e-a', [{ type: 'text', text: 'one' }]),
      userItem('e-u2', 'more'),
    ])
    messages = applyEntryUpsert(
      messages,
      assistantItem('e-a', [{ type: 'text', text: 'two' }]),
    )
    expect(messages.map((m) => m.id)).toEqual(['e-u', 'e-a:0', 'e-u2'])
    expect(messages[1]).toMatchObject({ content: 'two' })
  })

  it('pairs a function_result entry into the matching function-call row', () => {
    let messages = transcriptToMessages([
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'agent_call',
          arguments: { function: 'shell::run', payload: {} },
        },
      ]),
    ])
    messages = applyEntryUpsert(messages, resultItem('fr-fc-1', 'fc-1', 'ok'))
    expect(messages).toHaveLength(1)
    expect(messages[0]).toMatchObject({
      role: 'function-call',
      running: false,
      output: { content: [{ type: 'text', text: 'ok' }], details: {} },
    })
  })

  it('wraps errored function results in the error envelope', () => {
    let messages = transcriptToMessages([
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'shell::run',
          arguments: {},
        },
      ]),
    ])
    messages = applyEntryUpsert(
      messages,
      resultItem('fr-fc-1', 'fc-1', 'boom', true),
    )
    const row = messages[0] as { output?: { error?: { message?: string } } }
    expect(row.output?.error?.message).toBe('boom')
  })

  it('absorbs a locally-created fcall row (pending approval) into the entry segment', () => {
    const local: Message = {
      id: 'local-1',
      role: 'function-call',
      functionId: 'shell::run',
      input: {},
      running: true,
      pendingApproval: true,
      functionCallId: 'fc-1',
      createdAt: 0,
    }
    const next = applyEntryUpsert(
      [local],
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'shell::run',
          arguments: {},
        },
      ]),
    )
    expect(next).toHaveLength(1)
    expect(next[0]).toMatchObject({
      id: 'e-a:0',
      running: true,
      pendingApproval: true,
      functionCallId: 'fc-1',
    })
  })

  // Some models use the ids of an earlier turn again.
  describe('a call id that is used again', () => {
    const runs = (entry: string, command: string) =>
      assistantItem(entry, [
        {
          type: 'function_call',
          id: 'call_1',
          function_id: 'shell::run',
          arguments: { command },
        },
      ])
    const twoTurns = [
      runs('e-a', 'one'),
      resultItem('fr-a', 'call_1', 'first'),
      userItem('e-u', 'again'),
      runs('e-b', 'two'),
    ]
    const text = (out: string) => ({
      content: [{ type: 'text', text: out }],
      details: {},
    })
    const calls = (messages: Message[]) =>
      messages.flatMap((m) =>
        m.role === 'function-call'
          ? [{ id: m.id, input: m.input, output: m.output, running: m.running }]
          : [],
      )

    it('leaves the finished call its row, and the new one runs', () => {
      const messages = transcriptToMessages(twoTurns, 's', { working: true })
      expect(messages.map((m) => m.id)).toEqual(['e-a:0', 'e-u', 'e-b:0'])
      expect(calls(messages)).toEqual([
        {
          id: 'e-a:0',
          input: { command: 'one' },
          output: text('first'),
          running: false,
        },
        {
          id: 'e-b:0',
          input: { command: 'two' },
          output: undefined,
          running: true,
        },
      ])
    })

    it('gives each call its own result', () => {
      const messages = transcriptToMessages(
        [...twoTurns, resultItem('fr-b', 'call_1', 'second')],
        's',
      )
      expect(calls(messages).map((c) => c.output)).toEqual([
        text('first'),
        text('second'),
      ])
      // The first one's result, delivered once more.
      const again = applyEntryUpsert(
        messages,
        resultItem('fr-a', 'call_1', 'first'),
      )
      expect(calls(again)).toEqual(calls(messages))
    })

    it('pairs a result that comes before its call', () => {
      const messages = [
        resultItem('fr-b', 'call_1', 'second'),
        runs('e-b', 'two'),
      ].reduce(
        (held, item) => applyEntryUpsert(held, item),
        transcriptToMessages(twoTurns.slice(0, 3)),
      )
      expect(calls(messages).map((c) => c.output)).toEqual([
        text('first'),
        text('second'),
      ])
    })

    it.each([
      ['whole', false],
      ['left out of the page', true],
    ])(
      'pairs it also when nobody wrote in between, its result %s',
      (_what, elided) => {
        const late = resultItem('fr-b', 'call_1', 'second')
        const second = elided ? { ...late, elided: true } : late
        const messages = [second, runs('e-b', 'two')].reduce(
          (held, item) => applyEntryUpsert(held, item),
          transcriptToMessages(twoTurns.slice(0, 2)),
        )
        const rows = messages.filter((m) => m.role === 'function-call')
        expect(rows.map((m) => [m.id, m.resultEntryId])).toEqual([
          ['e-a:0', 'fr-a'],
          ['e-b:0', 'fr-b'],
        ])
        expect(rows[0].output).toEqual(text('first'))
        if (!elided) expect(rows[1].output).toEqual(text('second'))
      },
    )

    it('fills its own row again when a result comes twice', () => {
      const once = transcriptToMessages(twoTurns.slice(0, 2))
      const twice = applyEntryUpsert(
        once,
        resultItem('fr-a', 'call_1', 'first'),
      )
      expect(calls(twice)).toEqual(calls(once))
      expect(twice).toHaveLength(1)
    })

    it('does not take a result whose own call is on an older page', () => {
      const messages = transcriptToMessages(twoTurns.slice(1), 's', {
        working: true,
      })
      expect(calls(messages).map((c) => [c.output, c.running])).toEqual([
        [text('first'), undefined],
        [undefined, true],
      ])
    })

    it('stays when the later call is one the chat does not show', () => {
      const messages = applyEntryUpsert(
        transcriptToMessages([runs('e-a', 'one'), userItem('e-u', 'again')]),
        {
          entry_id: 'fr-b',
          message: {
            role: 'function_result',
            function_call_id: 'call_1',
            function_id: 'harness::set-description',
            content: [],
            details: {},
            is_error: false,
            timestamp: 3,
          },
        },
      )
      expect(calls(messages).map((c) => c.id)).toEqual(['e-a:0'])
    })

    it("leaves a sub-agent's waiting call alone", () => {
      const child: Message = {
        id: 'local-1',
        role: 'function-call',
        functionId: 'shell::run',
        input: { command: 'child' },
        pendingApproval: true,
        functionCallId: 'call_1',
        sessionId: 'child',
        createdAt: 0,
      }
      const messages = [
        runs('e-a', 'one'),
        resultItem('fr-a', 'call_1', 'first'),
      ].reduce(
        (held, item) => applyEntryUpsert(held, item, { sessionId: 's' }),
        [child] as Message[],
      )
      expect(messages[0]).toEqual(child)
      expect(calls(messages)[1]).toMatchObject({ output: text('first') })
    })
  })

  it('carries filesystemAccess and pendingAt through a snapshot re-derivation while pending', () => {
    const local: Message = {
      id: 'local-1',
      role: 'function-call',
      functionId: 'shell::fs::read',
      input: {},
      running: false,
      pendingApproval: true,
      functionCallId: 'fc-1',
      sessionId: 'sess-a',
      filesystemAccess: {
        requestedRoot: '/abs/existing/dir',
        errorCode: 'S215',
      },
      pendingAt: 7,
      createdAt: 0,
    }
    const next = applyEntryUpsert(
      [local],
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'shell::fs::read',
          arguments: {},
        },
      ]),
    )
    expect(next).toHaveLength(1)
    expect(next[0]).toMatchObject({
      id: 'e-a:0',
      pendingApproval: true,
      functionCallId: 'fc-1',
      filesystemAccess: {
        requestedRoot: '/abs/existing/dir',
        errorCode: 'S215',
      },
      pendingAt: 7,
    })
  })

  it('keeps the approval namespace when the transcript entry replaces the pending row', () => {
    const local: Message = {
      id: 'local-1',
      role: 'function-call',
      functionId: 'shell::exec',
      input: {},
      running: false,
      pendingApproval: true,
      functionCallId: 'fc-1',
      sessionId: 'sess-a',
      namespace: 'laptop',
      createdAt: 0,
    }
    const next = applyEntryUpsert(
      [local],
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'shell::exec',
          arguments: {},
        },
      ]),
    )
    expect(next).toHaveLength(1)
    expect(next[0]).toMatchObject({
      id: 'e-a:0',
      pendingApproval: true,
      namespace: 'laptop',
    })
  })

  describe('a transcript revision of a waiting call', () => {
    const waiting = (
      extra: Partial<FunctionCallMessage>,
    ): FunctionCallMessage => ({
      id: 'local-1',
      role: 'function-call',
      functionId: 'notes::update',
      input: { path: 'a' },
      pendingApproval: true,
      functionCallId: 'fc-1',
      createdAt: 0,
      ...extra,
    })
    const entry = (functionId: string, args: unknown) =>
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: functionId,
          arguments: args,
        },
      ])

    it("keeps the gate's function and request when they differ", () => {
      for (const inputExcerpt of [true, undefined]) {
        const [row] = applyEntryUpsert(
          [waiting({ inputExcerpt })],
          entry('notes::add', { path: 'a', lines: 5 }),
        )
        expect(row).toMatchObject({
          id: 'e-a:0',
          functionId: 'notes::update',
          input: { path: 'a' },
          inputExcerpt: true,
          writtenInput: { path: 'a', lines: 5 },
          pendingApproval: true,
        })
      }
    })

    it('keeps an empty request over arguments that are not sent', () => {
      const [row] = applyEntryUpsert(
        [waiting({ input: {}, inputExcerpt: true })],
        entry('notes::update', { path: 'a', payload: {} }),
      )
      expect(row).toMatchObject({ input: {}, inputExcerpt: true })
    })

    it("replaces the gate's excerpt with the whole request it came from", () => {
      const path = 'n'.repeat(300)
      const [row] = applyEntryUpsert(
        [
          waiting({
            input: { path: `${'n'.repeat(256)}…`, fs_scope: { root: '/w' } },
            inputExcerpt: true,
          }),
        ],
        entry('agent_call', { function: 'notes::update', payload: { path } }),
      )
      expect(row).toMatchObject({
        functionId: 'notes::update',
        input: { path, fs_scope: { root: '/w' } },
        unresolvedTarget: false,
      })
      expect((row as FunctionCallMessage).inputExcerpt).toBeUndefined()
    })

    /* Again on a row that already has the merged request, as a further
       revision finds it. */
    it('puts the whole values back into a request the harness changed', () => {
      const body = 'n'.repeat(300)
      const written = entry('agent_call', {
        function: 'notes::update',
        payload: { body, all: 'true' },
      })
      let messages: Message[] = [
        waiting({
          input: { body: `${'n'.repeat(256)}…`, all: true },
          inputExcerpt: true,
        }),
      ]
      for (let i = 0; i < 2; i++) {
        messages = applyEntryUpsert(messages, written)
        expect(messages[0]).toMatchObject({
          functionId: 'notes::update',
          input: { body, all: true },
          inputExcerpt: true,
        })
      }
    })

    /* The transcript doesn't say which part of these arguments was sent. The
       wrapper itself leaves no doubt. */
    it("shows the gate's copy as it is when the arguments read two ways", () => {
      const cut = { text: `${'n'.repeat(256)}…` }
      const whole = { text: 'n'.repeat(300) }
      const twoWays = [
        { function: 'notes::update', payload: whole },
        { n: 1, payload: whole },
        { ...whole, payload: { n: 1 } },
        { description: 'Update a note', payload: whole },
      ]
      for (const args of twoWays) {
        let messages: Message[] = [waiting({ input: cut, inputExcerpt: true })]
        for (let i = 0; i < 2; i++) {
          messages = applyEntryUpsert(messages, entry('notes::update', args))
          const row = messages[0] as FunctionCallMessage
          expect(row.inputExcerpt).toBe(true)
          expect(row.input).toEqual(cut)
          expect(row.writtenInput).toEqual(args)
        }
      }
      const [row] = applyEntryUpsert(
        [waiting({ input: cut, inputExcerpt: true })],
        entry('agent_call', {
          function: 'notes::update',
          n: 1,
          payload: whole,
        }),
      )
      expect(row).toMatchObject({ input: whole })
      expect((row as FunctionCallMessage).writtenInput).toBeUndefined()
    })

    it('puts no text back from a call that is still being written', () => {
      const input = { body: `${'n'.repeat(256)}…` }
      const payload = { body: `${'n'.repeat(256)} a sta` }
      for (const [functionId, args] of [
        ['agent_call', { function: 'notes::update', payload }],
        ['notes::update', { lines: 1, payload }],
      ] as const) {
        let [row] = entrySegments(
          entry(functionId, { ...args, _streaming: 'a sta' }),
        ) as FunctionCallMessage[]
        // The gate's event can be delivered more than once.
        for (let i = 0; i < 2; i++) {
          row = {
            ...row,
            ...heldCall({ functionId: 'notes::update', input }, row),
          }
          expect(row.input).toEqual(input)
          // What there is of it stays readable, as the agent's.
          expect(JSON.stringify(row.writtenInput)).toContain(payload.body)
        }
      }
    })

    it('takes the transcript for a call that is not waiting', () => {
      const [row] = applyEntryUpsert(
        [waiting({ pendingApproval: false, inputExcerpt: true })],
        entry('notes::add', { path: 'b' }),
      )
      expect(row).toMatchObject({
        functionId: 'notes::add',
        input: { path: 'b' },
      })
      expect((row as FunctionCallMessage).inputExcerpt).toBeUndefined()
    })
  })

  it('infers running for unpaired calls while the session is working', () => {
    const messages = applyEntryUpsert(
      [],
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'shell::run',
          arguments: {},
        },
      ]),
      { working: true },
    )
    expect(messages[0]).toMatchObject({
      role: 'function-call',
      running: true,
    })
  })

  it('does not infer running when the session is not working', () => {
    const messages = applyEntryUpsert(
      [],
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'shell::run',
          arguments: {},
        },
      ]),
    )
    expect((messages[0] as { running?: boolean }).running).toBeUndefined()
  })

  it('clears inferred running when the function_result pairs in', () => {
    let messages = applyEntryUpsert(
      [],
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'shell::run',
          arguments: {},
        },
      ]),
      { working: true },
    )
    messages = applyEntryUpsert(messages, resultItem('fr-fc-1', 'fc-1', 'ok'), {
      working: true,
    })
    expect(messages).toHaveLength(1)
    expect(messages[0]).toMatchObject({ running: false })
    // A later snapshot of the same entry keeps the paired call done.
    messages = applyEntryUpsert(
      messages,
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'shell::run',
          arguments: {},
        },
      ]),
      { working: true },
    )
    expect(messages[0]).toMatchObject({ running: false })
  })

  it('never marks a pending-approval call as running', () => {
    const local: Message = {
      id: 'local-1',
      role: 'function-call',
      functionId: 'shell::run',
      input: {},
      pendingApproval: true,
      functionCallId: 'fc-1',
      createdAt: 0,
    }
    const next = applyEntryUpsert(
      [local],
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'shell::run',
          arguments: {},
        },
      ]),
      { working: true },
    )
    expect(next[0]).toMatchObject({ pendingApproval: true })
    expect((next[0] as { running?: boolean }).running).toBeFalsy()
  })
})

describe('transcriptToMessages — running inference on hydration', () => {
  const call = (id: string) =>
    ({
      type: 'function_call',
      id,
      function_id: 'shell::run',
      arguments: {},
    }) as const

  it('marks unpaired calls of the last assistant entry while working', () => {
    const messages = transcriptToMessages(
      [
        userItem('e-u', 'go'),
        assistantItem('e-a', [call('fc-1')]),
        resultItem('fr-fc-1', 'fc-1', 'ok'),
        assistantItem('e-b', [call('fc-2')]),
      ],
      'sess-1',
      { working: true },
    )
    const rows = messages.filter((m) => m.role === 'function-call')
    expect(rows[0]).toMatchObject({ functionCallId: 'fc-1', running: false })
    expect(rows[1]).toMatchObject({ functionCallId: 'fc-2', running: true })
  })

  it('does not pulse historical unpaired calls (earlier entries or idle sessions)', () => {
    // Unpaired call in an EARLIER entry (interrupted turn) stays still even
    // while working.
    const working = transcriptToMessages(
      [
        assistantItem('e-a', [call('fc-1')]),
        assistantItem('e-b', [{ type: 'text', text: 'done' }]),
      ],
      'sess-1',
      { working: true },
    )
    const row = working.find((m) => m.role === 'function-call')
    expect((row as { running?: boolean }).running).toBeFalsy()

    // Idle session: nothing pulses.
    const idle = transcriptToMessages(
      [assistantItem('e-a', [call('fc-1')])],
      'sess-1',
    )
    expect((idle[0] as { running?: boolean }).running).toBeUndefined()
  })
})

describe('isCallSettled', () => {
  const row = (extra: Partial<FunctionCallMessage>): FunctionCallMessage => ({
    id: 'e_a:1',
    role: 'function-call',
    functionId: 'shell::exec',
    input: {},
    functionCallId: 'fc-1',
    createdAt: 1,
    ...extra,
  })

  it('is settled once an output or its result entry is known', () => {
    expect(isCallSettled(row({ running: true }))).toBe(false)
    expect(isCallSettled(row({ output: 'ok' }))).toBe(true)
    expect(isCallSettled(row({ resultEntryId: 'e_r1', unloaded: true }))).toBe(
      true,
    )
  })
})

describe('applyFcallPatch / clearTransientFlags', () => {
  it('patches the row matching functionCallId and reports found', () => {
    const messages = transcriptToMessages([
      assistantItem('e-a', [
        {
          type: 'function_call',
          id: 'fc-1',
          function_id: 'shell::run',
          arguments: {},
        },
      ]),
    ])
    const { messages: next, found } = applyFcallPatch(messages, 'fc-1', {
      running: true,
    })
    expect(found).toBe(true)
    expect(next[0]).toMatchObject({ running: true })
    expect(applyFcallPatch(next, 'fc-unknown', { running: true }).found).toBe(
      false,
    )
  })

  it('clears dangling streaming/running flags when the turn ends', () => {
    const messages: Message[] = [
      {
        id: 't',
        role: 'thought',
        content: 'x',
        durationMs: 0,
        streaming: true,
        createdAt: 0,
      },
      {
        id: 'a',
        role: 'assistant',
        content: 'y',
        streaming: true,
        createdAt: 0,
      },
      {
        id: 'f',
        role: 'function-call',
        functionId: 'shell::run',
        input: {},
        running: true,
        createdAt: 0,
      },
    ]
    const next = clearTransientFlags(messages)
    expect(
      next.map((m) => ('streaming' in m ? m.streaming : undefined)),
    ).toEqual([false, false, undefined])
    expect((next[2] as { running?: boolean }).running).toBe(false)
  })
})

/* Paged reads: `session::messages-tail` hands the inside of a collapsed run
   back as `elided` placeholders, and `session::messages-range` brings the
   whole entries later. The mapper must produce rows the group can count and
   swap in place without the reader noticing the seam. */
describe('elided placeholders', () => {
  function elidedCall(
    entryId: string,
    calls: Array<{
      id: string
      functionId: string
      arguments?: Record<string, unknown>
    }>,
    text?: string,
  ): TranscriptItem {
    return {
      ...assistantItem(
        entryId,
        [
          ...(text ? [{ type: 'text' as const, text }] : []),
          ...calls.map((c) => ({
            type: 'function_call' as const,
            id: c.id,
            function_id: c.functionId,
            arguments: c.arguments ?? {},
          })),
        ],
        'function_call',
      ),
      elided: true,
    }
  }

  function elidedResult(
    entryId: string,
    functionCallId: string,
    functionId = 'shell::run',
    isError = false,
  ): TranscriptItem {
    return {
      entry_id: entryId,
      elided: true,
      message: {
        role: 'function_result',
        function_call_id: functionCallId,
        function_id: functionId,
        content: [],
        details: null,
        is_error: isError,
        timestamp: 3,
      },
    }
  }

  it('maps an elided assistant to unloaded rows and keeps its prose', () => {
    const segments = entrySegments(
      elidedCall(
        'e_a1',
        [{ id: 'fc_1', functionId: 'shell::run' }],
        'Looking at the file.',
      ),
    )
    expect(segments).toHaveLength(2)
    expect(segments[0]).toMatchObject({
      id: 'e_a1:0',
      role: 'assistant',
      content: 'Looking at the file.',
    })
    expect(segments[1]).toMatchObject({
      id: 'e_a1:1',
      role: 'function-call',
      functionId: 'shell::run',
      functionCallId: 'fc_1',
      unloaded: true,
    })
    expect((segments[1] as FunctionCallMessage).input).toBeUndefined()
  })

  /* The wrapper's target lives in the arguments the page dropped; the result
     entry names the resolved function, so the row learns its label there. */
  it('lets an elided result name an agent_call placeholder', () => {
    const messages = transcriptToMessages([
      elidedCall('e_a1', [{ id: 'fc_1', functionId: 'agent_call' }]),
      elidedResult('e_r1', 'fc_1', 'coder::read-file'),
    ])
    expect(messages).toHaveLength(1)
    expect(messages[0]).toMatchObject({
      role: 'function-call',
      functionId: 'coder::read-file',
      unresolvedTarget: false,
      unloaded: true,
      resultEntryId: 'e_r1',
      running: false,
      pendingApproval: false,
    })
    expect(messages[0]).not.toHaveProperty('output')
  })

  it('keeps the error flag of an elided result on the unloaded row', () => {
    const messages = transcriptToMessages([
      elidedCall('e_a1', [{ id: 'fc_1', functionId: 'harness::todo' }]),
      elidedResult('e_r1', 'fc_1', 'harness::todo', true),
    ])
    expect(messages[0]).toMatchObject({ unloaded: true, failed: true })
    expect(messages[0]).not.toHaveProperty('output')
  })

  it.each(['the call', 'the result'])(
    'keeps that flag when the arguments come and %s was first',
    (first) => {
      const page = [
        elidedCall('e_a1', [{ id: 'fc_1', functionId: 'agent::subagent' }]),
        elidedResult('e_r1', 'fc_1', 'agent::subagent', true),
      ]
      if (first === 'the result') page.shift()
      const call = elidedCall('e_a1', [
        { id: 'fc_1', functionId: 'agent::subagent' },
      ])
      const whole = { ...call, elided: undefined }
      const messages = applyEntryUpsert(transcriptToMessages(page), whole)
      expect(messages).toHaveLength(1)
      expect(messages[0]).toMatchObject({ unloaded: true, failed: true })
    },
  )

  /* The page keeps an `agent_call` call's label (`function` +
     `description`) and drops its payload: a reloaded collapsed run reads
     the same as the live one did, instead of falling back to bare ids. */
  it('labels a paged-out agent_call row from its kept fields', () => {
    const segments = entrySegments(
      elidedCall('e_a1', [
        {
          id: 'fc_1',
          functionId: 'agent_call',
          arguments: {
            function: 'compose::status',
            description: '  Check existing containers ',
          },
        },
      ]),
    )
    expect(segments).toHaveLength(1)
    expect(segments[0]).toMatchObject({
      role: 'function-call',
      functionId: 'compose::status',
      description: 'Check existing containers',
      functionCallId: 'fc_1',
      unloaded: true,
    })
    expect(segments[0]).not.toHaveProperty('unresolvedTarget')
    expect((segments[0] as FunctionCallMessage).input).toBeUndefined()

    // Its elided result settles the row without touching the label.
    const messages = transcriptToMessages([
      elidedCall('e_a1', [
        {
          id: 'fc_1',
          functionId: 'agent_call',
          arguments: {
            function: 'compose::status',
            description: 'Check existing containers',
          },
        },
      ]),
      elidedResult('e_r1', 'fc_1', 'compose::status'),
    ])
    expect(messages[0]).toMatchObject({
      functionId: 'compose::status',
      description: 'Check existing containers',
      unresolvedTarget: false,
      unloaded: true,
      running: false,
    })
  })

  it('keeps a paged-out agent_call row unresolved without a target', () => {
    const segments = entrySegments(
      elidedCall('e_a1', [
        {
          id: 'fc_1',
          functionId: 'agent_call',
          arguments: { description: 'Read the config' },
        },
      ]),
    )
    expect(segments[0]).toMatchObject({
      functionId: 'agent_call',
      description: 'Read the config',
      unresolvedTarget: true,
      unloaded: true,
    })
  })

  /* The whole entry replacing the placeholder keeps the label even when
     its own arguments carry none (and swaps in its own when they do). */
  it('keeps the placeholder description when the whole entry lands', () => {
    const page = transcriptToMessages([
      elidedCall('e_a1', [
        {
          id: 'fc_1',
          functionId: 'agent_call',
          arguments: { function: 'fs::read', description: 'Read the config' },
        },
      ]),
    ])
    const whole = applyEntryUpsert(
      page,
      assistantItem(
        'e_a1',
        [
          {
            type: 'function_call',
            id: 'fc_1',
            function_id: 'agent_call',
            arguments: { function: 'fs::read', payload: { path: 'a.yaml' } },
          },
        ],
        'function_call',
      ),
    )
    expect(whole[0]).toMatchObject({
      functionId: 'fs::read',
      description: 'Read the config',
      input: { path: 'a.yaml' },
    })

    const relabeled = applyEntryUpsert(
      page,
      assistantItem(
        'e_a1',
        [
          {
            type: 'function_call',
            id: 'fc_1',
            function_id: 'agent_call',
            arguments: {
              function: 'fs::read',
              description: 'Read the YAML config',
              payload: { path: 'a.yaml' },
            },
          },
        ],
        'function_call',
      ),
    )
    expect(relabeled[0]).toMatchObject({ description: 'Read the YAML config' })
  })

  it('never marks a placeholder running while the session works', () => {
    const messages = transcriptToMessages(
      [
        elidedCall('e_a1', [{ id: 'fc_1', functionId: 'shell::run' }]),
        elidedResult('e_r1', 'fc_1'),
      ],
      's-1',
      { working: true },
    )
    expect(messages[0]).toMatchObject({ unloaded: true, running: false })
    const bare = applyEntryUpsert(
      [],
      elidedCall('e_a2', [{ id: 'fc_2', functionId: 'shell::run' }]),
      { working: true },
    )
    expect(bare[0]).toMatchObject({ unloaded: true })
    expect((bare[0] as FunctionCallMessage).running).toBeUndefined()
  })

  describe('a long result that comes as its brief', () => {
    const text = (n: number) => `first\n${'a line\n'.repeat(n)}last`
    const call = assistantItem(
      'e_a1',
      [
        {
          type: 'function_call',
          id: 'fc_1',
          function_id: 'coder::read-file',
          arguments: { path: 'a.ts' },
        },
      ],
      'function_call',
    )
    const whole = (n: number, revision = 0): TranscriptItem => ({
      ...resultItem('e_r1', 'fc_1', text(n)),
      revision,
    })
    const inBrief = (n: number, revision = 0): TranscriptItem => {
      const { message } = whole(n)
      if (message?.role !== 'function_result') throw new Error('no result')
      const brief = briefOf(message)
      if (!brief) throw new Error('no brief')
      return {
        ...elidedResult('e_r1', 'fc_1', 'coder::read-file'),
        brief,
        revision,
      }
    }
    const output = (n: number) => ({
      content: [{ type: 'text', text: text(n) }],
      details: {},
    })

    it('settles the row, which has its arguments and the brief', () => {
      const [row] = transcriptToMessages([call, inBrief(900)], 's-1', {
        working: true,
      })
      expect(row).toMatchObject({
        input: { path: 'a.ts' },
        running: false,
        unloaded: true,
        brief: { content: [{ type: 'text', text: 'first\n…\nlast' }] },
      })
      expect(row).not.toHaveProperty('output')
    })

    it('makes way for the whole one when the row is opened', () => {
      const again = applyEntryUpsert(
        transcriptToMessages([call, inBrief(900)]),
        call,
      )
      expect(again[0]).toMatchObject({ unloaded: true, brief: { details: {} } })
      const [row] = applyEntryUpsert(again, whole(900))
      expect(row).toMatchObject({ unloaded: false, output: output(900) })
      expect(row).toHaveProperty('brief', undefined)
    })

    it('leaves a whole output this window holds', () => {
      const held = transcriptToMessages([call, whole(900)])
      const [row] = applyEntryUpsert(held, inBrief(900))
      expect(row).toMatchObject({ unloaded: false, output: output(900) })
    })

    // Of the same size, too: it goes by the revision.
    it('says when the result has changed since: the old output goes', () => {
      const held = transcriptToMessages([call, whole(900)])
      const [row] = applyEntryUpsert(held, inBrief(900, 1))
      expect(row).toMatchObject({ unloaded: true, input: { path: 'a.ts' } })
      expect(row).toHaveProperty('output', undefined)
    })

    it('stays with its arguments when a later page leaves both out', () => {
      const held = transcriptToMessages([call, inBrief(900)])
      const page = [
        elidedCall('e_a1', [{ id: 'fc_1', functionId: 'coder::read-file' }]),
        elidedResult('e_r1', 'fc_1', 'coder::read-file'),
      ]
      const [row] = page.reduce(
        (rows, item) => applyEntryUpsert(rows, item),
        held,
      )
      expect(row).toMatchObject({
        input: { path: 'a.ts' },
        unloaded: true,
        brief: { details: {} },
      })
    })

    it('stands for a call whose own entry is lost, too', () => {
      const page = transcriptToMessages([inBrief(900, 2)])
      expect(page[0]).toMatchObject({ unloaded: true, brief: { details: {} } })
      expect(applyEntryUpsert(page, inBrief(800, 1))).toEqual(page)
      // Opened, it shows its output: no call comes that it could wait for.
      expect(applyEntryUpsert(page, whole(900, 2))[0]).toMatchObject({
        unloaded: false,
        output: output(900),
      })
    })

    it('leaves the words of an older brief behind, too', () => {
      const held = transcriptToMessages([call, inBrief(900)])
      const leftOut = {
        ...elidedResult('e_r1', 'fc_1', 'coder::read-file'),
        revision: 1,
      }
      expect(applyEntryUpsert(held, leftOut)[0]).toMatchObject({
        unloaded: true,
        brief: undefined,
      })
    })

    it('takes nothing older than what the row has', () => {
      const held = transcriptToMessages([call, whole(900, 2)])
      for (const older of [inBrief(800, 1), whole(800, 1)])
        expect(applyEntryUpsert(held, older)[0]).toMatchObject({
          unloaded: false,
          output: output(900),
          resultRevision: 2,
        })
      const [row] = applyEntryUpsert(
        transcriptToMessages([call, inBrief(900, 2)]),
        inBrief(800, 1),
      )
      expect(row).toMatchObject({ resultRevision: 2 })
      expect(applyEntryUpsert([row], whole(800, 1))).toEqual([row])
    })

    it('is no longer red when a failed result turned out well', () => {
      const held = transcriptToMessages([
        call,
        {
          ...elidedResult('e_r1', 'fc_1', 'coder::read-file', true),
          revision: 0,
        },
      ])
      expect(held[0]).toMatchObject({ unloaded: true, failed: true })
      expect(applyEntryUpsert(held, inBrief(900, 1))[0]).toMatchObject({
        unloaded: true,
        failed: false,
      })
    })
  })

  it('records the result entry on a whole row too', () => {
    const messages = transcriptToMessages([
      assistantItem(
        'e_a1',
        [
          {
            type: 'function_call',
            id: 'fc_1',
            function_id: 'shell::run',
            arguments: { command: 'ls' },
          },
        ],
        'function_call',
      ),
      resultItem('e_r1', 'fc_1', 'ok'),
    ])
    expect(messages[0]).toMatchObject({
      resultEntryId: 'e_r1',
      unloaded: false,
      output: { content: [{ type: 'text', text: 'ok' }], details: {} },
    })
  })

  it('keeps a placeholder for a lost assistant snapshot', () => {
    const messages = transcriptToMessages([elidedResult('e_r1', 'fc_1')])
    expect(messages).toHaveLength(1)
    expect(messages[0]).toMatchObject({
      id: 'e_r1',
      role: 'function-call',
      functionCallId: 'fc_1',
      unloaded: true,
      resultEntryId: 'e_r1',
    })
    expect(messages[0]).not.toHaveProperty('output')
  })

  /* "Show all": the range read answers with the whole assistant entry and
     its result. Each replaces its placeholder in place — same call id, same
     position — and the flag clears only once the result has landed. */
  it('replaces the placeholder in place from a range read', () => {
    const page = transcriptToMessages([
      userItem('e_u1', 'go'),
      elidedCall('e_a1', [{ id: 'fc_1', functionId: 'shell::run' }]),
      elidedResult('e_r1', 'fc_1'),
      userItem('e_u2', 'thanks'),
    ])
    expect(page.map((m) => m.id)).toEqual(['e_u1', 'e_a1:0', 'e_u2'])

    const withCall = applyEntryUpsert(
      page,
      assistantItem(
        'e_a1',
        [
          {
            type: 'function_call',
            id: 'fc_1',
            function_id: 'shell::run',
            arguments: { command: 'ls' },
          },
        ],
        'function_call',
      ),
    )
    expect(withCall.map((m) => m.id)).toEqual(['e_u1', 'e_a1:0', 'e_u2'])
    expect(withCall[1]).toMatchObject({
      functionCallId: 'fc_1',
      input: { command: 'ls' },
      // The result is still on its way: the row stays a placeholder.
      unloaded: true,
      resultEntryId: 'e_r1',
    })

    const whole = applyEntryUpsert(withCall, resultItem('e_r1', 'fc_1', 'ok'))
    expect(whole.map((m) => m.id)).toEqual(['e_u1', 'e_a1:0', 'e_u2'])
    expect(whole[1]).toMatchObject({
      functionCallId: 'fc_1',
      input: { command: 'ls' },
      unloaded: false,
      output: { content: [{ type: 'text', text: 'ok' }], details: {} },
    })
  })

  /* Two overlapping range reads (a card open racing "show all") can land a
     result before its call's arguments when the read carrying the call fails.
     The row keeps the output but stays a placeholder until the call lands. */
  it('keeps a placeholder unloaded when only its result lands', () => {
    const page = transcriptToMessages([
      elidedCall('e_a1', [{ id: 'fc_1', functionId: 'shell::run' }]),
      elidedResult('e_r1', 'fc_1'),
    ])
    const resultOnly = applyEntryUpsert(page, resultItem('e_r1', 'fc_1', 'ok'))
    expect(resultOnly[0]).toMatchObject({
      unloaded: true,
      output: { content: [{ type: 'text', text: 'ok' }], details: {} },
    })
    expect((resultOnly[0] as FunctionCallMessage).input).toBeUndefined()

    const whole = applyEntryUpsert(
      resultOnly,
      assistantItem(
        'e_a1',
        [
          {
            type: 'function_call',
            id: 'fc_1',
            function_id: 'shell::run',
            arguments: { command: 'ls' },
          },
        ],
        'function_call',
      ),
    )
    expect(whole[0]).toMatchObject({
      input: { command: 'ls' },
      output: { content: [{ type: 'text', text: 'ok' }], details: {} },
    })
    expect((whole[0] as FunctionCallMessage).unloaded).toBeFalsy()
  })

  /* A held call can be a placeholder: the gate's excerpt then stands in for
     its arguments, and they are still to be read once it settled. */
  it("keeps a placeholder unloaded when it only has the gate's excerpt", () => {
    const [row] = transcriptToMessages([
      elidedCall('e_a1', [{ id: 'fc_1', functionId: 'shell::run' }]),
    ])
    const held = { ...row, input: { command: 'l…' }, inputExcerpt: true }
    const settled = applyEntryUpsert(
      [held as Message],
      resultItem('e_r1', 'fc_1', 'ok'),
    )
    expect(settled[0]).toMatchObject({ unloaded: true })
  })

  /* A reconnect re-reads the tail, which elides a run the window already
     holds whole. The re-read must not turn loaded rows back into skeletons. */
  it('keeps a loaded row when a re-read page elides it', () => {
    const loaded = transcriptToMessages([
      assistantItem(
        'e_a1',
        [
          {
            type: 'function_call',
            id: 'fc_1',
            function_id: 'shell::run',
            arguments: { command: 'ls' },
          },
        ],
        'function_call',
      ),
      resultItem('e_r1', 'fc_1', 'ok'),
    ])
    let next = applyEntryUpsert(
      loaded,
      elidedCall('e_a1', [{ id: 'fc_1', functionId: 'shell::run' }]),
    )
    next = applyEntryUpsert(next, elidedResult('e_r1', 'fc_1'))
    expect(next).toHaveLength(1)
    expect(next[0]).toMatchObject({
      id: 'e_a1:0',
      input: { command: 'ls' },
      output: { content: [{ type: 'text', text: 'ok' }], details: {} },
    })
    expect((next[0] as FunctionCallMessage).unloaded).not.toBe(true)
  })
})

describe('prependTranscript', () => {
  it('puts the older page first, dedupes by id, and leaves the tail alone', () => {
    const tail = transcriptToMessages([
      userItem('e_u3', 'three'),
      assistantItem('e_a3', [{ type: 'text', text: 'and three' }]),
    ])
    const older: TranscriptItem[] = [
      userItem('e_u1', 'one'),
      assistantItem('e_a1', [{ type: 'text', text: 'and one' }]),
      userItem('e_u2', 'two'),
      // The anchor entry can come back on the page boundary.
      userItem('e_u3', 'three'),
    ]
    const merged = prependTranscript(tail, older, 's-1')
    expect(merged.map((m) => m.id)).toEqual([
      'e_u1',
      'e_a1:0',
      'e_u2',
      'e_u3',
      'e_a3:0',
    ])
    // The tail's own objects are the ones in the result, untouched.
    expect(merged[3]).toBe(tail[0])
    expect(merged[4]).toBe(tail[1])
  })

  it('returns the same list for an empty or fully duplicate page', () => {
    const tail = transcriptToMessages([userItem('e_u1', 'one')])
    expect(prependTranscript(tail, [])).toBe(tail)
    expect(prependTranscript(tail, [userItem('e_u1', 'one')])).toBe(tail)
  })
})

describe('queuedRowText', () => {
  it('shows a queued notification by its label, not its raw event', () => {
    expect(
      queuedRowText({
        id: 'e_fire_sub_1_1',
        text: '[notification] workflow r_1: {"run_id":"r_1","status":"completed"}',
      }),
    ).toBe('Notification · workflow r_1')
    expect(
      queuedRowText({
        id: 'e_expire_sub_1',
        text: '[notification] observer expired without firing: workflow::on-run-completed (binding sub_1)',
      }),
    ).toBe(
      'Notification · Stopped observing workflow::on-run-completed · expired before it fired',
    )
    // Legacy prefix from a harness built before the observer rename, as
    // persisted transcripts and queues still carry it.
    expect(
      queuedRowText({
        id: 'e_expire_sub_1',
        text: '[notification] wake expired unfired: workflow::on-run-completed (binding sub_1)',
      }),
    ).toBe(
      'Notification · Stopped observing workflow::on-run-completed · expired before it fired',
    )
    // Unlabeled: a colon inside the JSON is not a label.
    expect(
      queuedRowText({
        id: 'e_fire_sub_1_2',
        text: '[notification] {"a": "b: c"}',
      }),
    ).toBe('Notification')
    // A notification id outside the prefix list is known by its origin.
    expect(
      queuedRowText({
        id: 'e_untranslated_sub_1',
        text: '[notification] binding sub_1 (was watching x::y) was RETIRED: gone',
        origin: { notification: true, binding: 'sub_1' },
      }),
    ).toBe('Notification · Stopped observing x::y')
  })

  it('leaves a queued user message unchanged', () => {
    const text = '[notification] typed: by hand'
    expect(queuedRowText({ id: 'e_idem_k1', text })).toBe(text)
  })
})

/* The record keeps no thinking timing, so the window times a thought it
   watches stream. An assistant entry's timestamp is when the model call
   began, which is when a thought that opens the reply began too. */
describe('thought timing', () => {
  afterEach(() => vi.useRealTimers())

  const thinking = { type: 'thinking' as const, text: 'pondering' }
  const text = { type: 'text' as const, text: 'first, a word' }
  const call = {
    type: 'function_call' as const,
    id: 'fc-1',
    function_id: 'shell::run',
    arguments: { command: 'ls' },
  }
  const live = { streaming: true, working: true }
  // The model call behind entry `e-a` began at 9s.
  const reply = (
    content: Extract<AgentMessage, { role: 'assistant' }>['content'],
    calledAt = 9_000,
  ): TranscriptItem => {
    const item = assistantItem('e-a', content, 'function_call')
    return {
      ...item,
      message: { ...item.message, timestamp: calledAt } as AgentMessage,
    }
  }
  const thoughtOf = (messages: Message[]) =>
    messages.find((m): m is ThoughtMessage => m.role === 'thought')

  it('times a thought that opens the reply from the model call to the frame that settles it', () => {
    vi.useFakeTimers()
    vi.setSystemTime(10_000)
    let messages = applyEntryUpsert([], reply([thinking]), live)
    expect(thoughtOf(messages)).toMatchObject({
      streaming: true,
      startedAt: 9_000,
      durationMs: 0,
    })
    vi.setSystemTime(12_000)
    messages = applyEntryUpsert(
      messages,
      reply([{ ...thinking, text: 'pondering more' }]),
      live,
    )
    expect(thoughtOf(messages)?.startedAt).toBe(9_000)
    vi.setSystemTime(14_500)
    messages = applyEntryUpsert(messages, reply([thinking, call]), live)
    const settled = thoughtOf(messages)
    expect(settled?.durationMs).toBe(5_500)
    expect(settled?.streaming).toBeFalsy()
    expect(settled && 'startedAt' in settled).toBe(false)

    // A later re-read of the same entry keeps the measured duration.
    vi.setSystemTime(20_000)
    messages = applyEntryUpsert(messages, reply([thinking, call]))
    expect(thoughtOf(messages)?.durationMs).toBe(5_500)
  })

  it('times a thought later in the reply from when it was first seen', () => {
    vi.useFakeTimers()
    vi.setSystemTime(10_000)
    let messages = applyEntryUpsert([], reply([text, thinking]), live)
    expect(thoughtOf(messages)?.startedAt).toBe(10_000)
    vi.setSystemTime(11_000)
    messages = applyEntryUpsert(messages, reply([text, thinking, call]), live)
    expect(thoughtOf(messages)?.durationMs).toBe(1_000)
  })

  it('does not trust a call time from a clock that disagrees with this one', () => {
    vi.useFakeTimers()
    vi.setSystemTime(10_000)
    const ahead = applyEntryUpsert([], reply([thinking], 60_000), live)
    expect(thoughtOf(ahead)?.startedAt).toBe(10_000)
    const stale = applyEntryUpsert([], reply([thinking], -3_600_000), live)
    expect(thoughtOf(stale)?.startedAt).toBe(10_000)
  })

  it('leaves a thought it never saw stream without a duration', () => {
    const messages = transcriptToMessages([reply([thinking, call])])
    expect(thoughtOf(messages)?.durationMs).toBe(0)
  })

  it('settles a thought still streaming when the turn ends', () => {
    vi.useFakeTimers()
    vi.setSystemTime(10_000)
    const messages = applyEntryUpsert([], reply([thinking]), live)
    vi.setSystemTime(12_000)
    const settled = thoughtOf(clearTransientFlags(messages))
    expect(settled).toMatchObject({ streaming: false, durationMs: 3_000 })
    expect(settled && 'startedAt' in settled).toBe(false)
  })

  it('keeps a known duration over an unknown one', () => {
    const prior: ThoughtMessage = {
      id: 't',
      role: 'thought',
      content: 'x',
      durationMs: 900,
      createdAt: 0,
    }
    expect(timeThought({ ...prior, durationMs: 0 }, prior).durationMs).toBe(900)
  })
})

describe('Claude Code account failures (chat-projects D147)', () => {
  const failureOf = (data: Record<string, unknown>) => {
    const [notice] = entrySegments({
      entry_id: 'e-limit-error',
      custom: { custom_type: 'error', data: { status: 'error', ...data } },
    })
    if (notice.role !== 'system') throw new Error('expected a system notice')
    return notice.failure
  }

  it('reads the usage limit out of the details', () => {
    expect(
      failureOf({
        code: 'llm.usage_limit',
        class: 'llm.usage_limit',
        summary: 'Claude Code usage limit reached.',
        details: {
          usage_limit: true,
          window: 'five_hour',
          resets_at_ms: 1_764_000_000_000,
          account: 'personal',
        },
      })?.usageLimit,
    ).toEqual({
      window: 'five_hour',
      resetsAtMs: 1_764_000_000_000,
      account: 'personal',
    })
  })

  it("reads the router's error_details and a class without its window", () => {
    expect(
      failureOf({
        code: 'router/provider_rejected',
        class: 'llm.usage_limit',
        error_details: { usage_limit: true, window: 'month', account: 'work' },
      })?.usageLimit,
    ).toEqual({ window: null, resetsAtMs: null, account: 'work' })
  })

  it('names the removed account of harness.unknown_account', () => {
    const failure = failureOf({
      code: 'harness.unknown_account',
      details: { account: 'old-team' },
    })
    expect(failure?.unknownAccount).toBe('old-team')
    expect(failure?.usageLimit).toBeUndefined()
  })

  it('leaves other failures alone', () => {
    const failure = failureOf({
      code: 'llm.permanent',
      class: 'llm.permanent',
      detail: 'usage limit',
    })
    expect(failure?.usageLimit).toBeUndefined()
    expect(failure?.unknownAccount).toBeUndefined()
  })
})
