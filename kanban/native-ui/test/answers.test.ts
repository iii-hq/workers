/**
 * What waits for the person: a card with its question and its answers, the
 * phone's first tab, the question on its ticket, and what goes wrong with an
 * answer (twice, refused, given somewhere else, withdrawn, offline).
 */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import {
  callsOf,
  cards,
  countOf,
  FakeKanban,
  goTo,
  itemOf,
  keysOf,
  laneOrder,
  openCard,
  sample,
  shown,
  start,
  talkOf,
  topCard,
  unanswered,
} from './fake'

const WIDE = { windowClass: 'wide', width: 1320 } as const
const OVERLAP = {
  header: 'Overlap',
  question: 'How long do both keys work? Longer is safer.',
  options: [
    { label: '7 days', description: 'Receivers have a week' },
    { label: '30 days', description: 'Receivers have a month', recommended: true },
  ],
}

function asked(questions: Record<string, unknown> | Record<string, unknown>[] = OVERLAP) {
  const fake = sample()
  return { fake, question: fake.ask('KAN-1', questions, { why: 'The docs say nothing.' }) }
}
/** The Button kind `primary`, as the host holds it. */
const PRIMARY = 1
const card = (host: TestHost) => cards(host, 'in_progress')[0]
const touch = (host: TestHost, i: number, lane = 'in_progress') =>
  host.itemPress(`lane:${lane}`, 't1', { type: 'Button', testTag: `answer-${i}` })
const sent = (host: TestHost) => callsOf(host, 'question::answer')

describe('a card that waits', () => {
  it('says its question, and one touch on an answer sends it as the person', async () => {
    const { fake, question } = asked()
    const { host } = await start({ fake })
    expect(card(host)).toMatchObject({
      kind: 1,
      line: 'How long do both keys work?',
      a0: '7 days',
      a1: '30 days',
      k1: PRIMARY,
      opens: false,
    })
    await touch(host, 1)
    await host.settle()
    expect(sent(host)).toEqual([
      { ticket_id: 't1', comment_id: question.id, answers: [{ header: 'Overlap', choice: '30 days' }], user: 'user' },
    ])
    expect(host.toasts.at(-1)).toEqual({ text: 'KAN-1: 30 days', kind: 'success' })
    expect(card(host)).toMatchObject({ kind: 0, waits: false })
    // The card stayed in its lane: only its question went.
    expect(callsOf(host, 'ticket::move')).toEqual([])
  })

  it('shows the answer on its way, and a second touch, on any answer, sends nothing', async () => {
    const { fake } = asked()
    const { host } = await start({ fake })
    fake.hold('question::answer')
    await touch(host, 0)
    expect(card(host)).toMatchObject({ l0: true, l1: false, free: false })
    await expect(touch(host, 0)).rejects.toThrow('not enabled')
    await expect(touch(host, 1)).rejects.toThrow('not enabled')
    // On the ticket too, opened meanwhile.
    await openCard(host, 'in_progress', 't1')
    await host.press('option-0-1')
    expect(sent(host)).toHaveLength(1)
    fake.release('question::answer')
    await host.settle()
    expect(card(host)).toMatchObject({ kind: 0 })
  })

  it('a refusal says why in words, and gives the choice back', async () => {
    const { fake } = asked()
    let full = true
    fake.overrides['question::answer'] = (p) => {
      if (full) throw new HostError('invocation_failed', 'The session of this agent is gone')
      delete fake.overrides['question::answer']
      return fake.answer('kanban::question::answer', p)
    }
    const { host } = await start({ fake })
    await touch(host, 0)
    await host.settle()
    expect(host.toasts.at(-1)).toEqual({
      text: "Couldn't answer KAN-1: The session of this agent is gone",
      kind: 'error',
    })
    expect(card(host)).toMatchObject({ kind: 1, free: true, l0: false })
    full = false
    await touch(host, 0)
    await host.settle()
    expect(card(host)).toMatchObject({ kind: 0 })
  })

  it('the codes of the workers a refusal came through are not words for a person', async () => {
    const { fake } = asked()
    fake.overrides['question::answer'] = () => {
      throw new HostError(
        'invocation_failed',
        'remote error (invocation_failed): handler error: harness/invalid_request: Not this one: it is over',
      )
    }
    const { host } = await start({ fake })
    await touch(host, 0)
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe("Couldn't answer KAN-1: Not this one: it is over")
  })

  it('answered in the Chat at the same moment: the touch is told so, and the card closes', async () => {
    const { fake, question } = asked()
    fake.taken.set(question.id, 'chat')
    const { host } = await start({ fake })
    await touch(host, 0)
    // The answer of the Chat lands on the board while this one is refused.
    fake.settleAsk(question, 'answered', 'Overlap: 7 days')
    await fake.told()
    expect(host.toasts.at(-1)?.text).toContain('It was already answered in the Chat')
    expect(card(host)).toMatchObject({ kind: 0 })
  })

  it('one that had ended before the answer came is not said to be answered with it', async () => {
    for (const [outcome, how] of [
      ['withdrawn', 'The question was taken back'],
      ['expired_default', 'Nobody answered in time, so it went on by itself'],
    ]) {
      const { fake, question } = asked()
      fake.overrides['question::answer'] = () => {
        fake.settleAsk(question, outcome, '')
        return { outcome }
      }
      const { host } = await start({ fake })
      await touch(host, 1)
      await fake.told()
      expect(host.toasts).toEqual([{ text: `KAN-1: ${how}`, kind: 'info' }])
      expect(card(host)).toMatchObject({ kind: 0 })
    }
  })

  it('an answer given somewhere else, or a question taken back, closes the card by itself', async () => {
    for (const outcome of ['answered', 'withdrawn', 'expired_default']) {
      const { fake, question } = asked()
      const { host } = await start({ fake })
      const reads = callsOf(host, 'question::list').length
      fake.settleAsk(question, outcome, outcome === 'answered' ? 'Overlap: 7 days' : '')
      await fake.told()
      expect(card(host)).toMatchObject({ kind: 0 })
      expect(callsOf(host, 'question::list')).toHaveLength(reads)
      expect(sent(host)).toEqual([])
    }
  })

  it('a question asked while the board is on screen turns its card, without a read', async () => {
    const fake = sample()
    const { host } = await start({ fake })
    fake.ask('KAN-1', OVERLAP)
    await fake.told()
    expect(card(host)).toMatchObject({ kind: 1, a0: '7 days' })
    expect(callsOf(host, 'question::list')).toHaveLength(1)
    expect(laneOrder(host)[0]).toBe('@you')
  })

  it('too much for a card (several questions, words, long answers): "Answer" opens the ticket', async () => {
    const many = [OVERLAP, { header: 'Docs', question: 'And the docs?', options: ['Now', 'Later'] }]
    for (const questions of [many, { header: 'Name', question: 'What is it called?' }]) {
      const { fake } = asked(questions)
      const { host } = await start({ fake })
      expect(card(host)).toMatchObject({ kind: 1, opens: true, hasA0: false })
      await host.itemPress('lane:in_progress', 't1', { type: 'Button', testTag: 'answer' })
      expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-1' } })
      expect(sent(host)).toEqual([])
    }
  })

  it('offline nothing is sent, and it says so', async () => {
    const { fake } = asked()
    const { host } = await start({ fake })
    await host.env({ online: false })
    await touch(host, 0)
    await host.settle()
    expect(sent(host)).toEqual([])
    expect(host.toasts.at(-1)).toMatchObject({ kind: 'error' })
    expect(card(host)).toMatchObject({ kind: 1, free: true })
  })

  it('a worker without questions still shows its board, and what the cards count', async () => {
    const { fake } = asked()
    fake.overrides['question::list'] = () => {
      throw new HostError('function_not_found', 'Function kanban::question::list not found')
    }
    const { host } = await start({ fake })
    expect(host.findAll('board-error')).toHaveLength(0)
    expect(card(host)).toMatchObject({ kind: 1, line: 'Waits for your answer', opens: true })
  })

  it('one an agent answered by itself, already closed, waits for nobody', async () => {
    const fake = sample()
    const q = fake.ask('KAN-1', OVERLAP)
    fake.settleAsk(q, 'withdrawn', '')
    const { host } = await start({ fake })
    expect(card(host)).toMatchObject({ kind: 0 })
  })
})

describe('for you', () => {
  it('is the first tab of a phone while something waits, the newest question first, and goes when nothing does', async () => {
    const fake = sample()
    fake.ask('KAN-4', { header: 'Go', question: 'Ship it?', options: ['Yes', 'No'] })
    fake.ask('KAN-1', OVERLAP)
    const { host } = await start({ fake })
    expect(host.lanes('lanes').titles).toEqual([
      'For you',
      'To do',
      'In progress',
      'In review',
      'Done',
      'Backlog',
      'Canceled',
    ])
    expect(host.lanes('lanes').selected).toBe(0)
    expect(countOf(host, '@you')).toBe('2')
    expect(keysOf(host, '@you')).toEqual(['KAN-1', 'KAN-4'])
    // Nothing is dropped among what waits.
    expect(host.prop('lane:@you', 'dragGroup')).toBeFalsy()
    await touch(host, 0, '@you')
    await host.settle()
    expect(keysOf(host, '@you')).toEqual(['KAN-4'])
    await host.itemPress('lane:@you', 't4', { type: 'Button', testTag: 'answer-0' })
    await host.settle()
    expect(laneOrder(host)).not.toContain('@you')
    expect(host.failed).toBeNull()
  })

  it('the tab of a person who was in a column stays there when a question comes', async () => {
    const fake = sample()
    const { host } = await start({ fake })
    await goTo(host, 'in_review')
    fake.ask('KAN-1', OVERLAP)
    await fake.told()
    expect(laneOrder(host)[host.lanes('lanes').selected]).toBe('in_review')
  })

  it('on a wide screen a line says how many, and goes through them', async () => {
    const { fake } = asked()
    const { host } = await start({ fake, env: WIDE })
    expect(laneOrder(host)).not.toContain('@you')
    expect(host.findAll({ type: 'Text', text: '1 for you' })).toHaveLength(1)
    await host.press('go-through')
    expect(topCard(host)).toMatchObject({ params: { key: 'KAN-1' } })
  })

  it('a question on a ticket past the first rows of its column is found: the whole board is read', async () => {
    const fake = new FakeKanban()
    for (let i = 0; i < 80; i++) fake.add({ title: `B${i}`, status: 'todo' })
    fake.ask('KAN-70', OVERLAP)
    const { host } = await start({ fake })
    expect(keysOf(host, '@you')).toEqual(['KAN-70'])
  })
})

describe('the question on its ticket', () => {
  it('says each option in its words, marks the advice, and one touch answers in place', async () => {
    const { fake } = asked()
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    const texts = host.findAll({ type: 'Text' }, { within: host.find('question').id }).map((n) => n.props?.text)
    expect(texts).toEqual(
      expect.arrayContaining([
        'Tech Lead asks',
        'How long do both keys work?',
        'Longer is safer.',
        'The docs say nothing.',
        '7 days',
        'Receivers have a week',
        '30 days',
        'Its advice: Receivers have a month',
      ]),
    )
    await host.press('option-0-1')
    await host.settle()
    expect(sent(host)[0]).toMatchObject({ answers: [{ header: 'Overlap', choice: '30 days' }] })
    expect(host.findAll('question')).toHaveLength(0)
    // Its place says how it went, and the conversation has both.
    expect(host.findAll({ type: 'Text', text: 'You answered: 30 days' })).toHaveLength(1)
    expect(
      talkOf(host)
        .filter((r) => r.kind === 1)
        .map((r) => [r.who, r.isReply]),
    ).toEqual([
      ['Tech Lead', false],
      ['You', true],
    ])
    expect(callsOf(host, 'ticket::get')).toHaveLength(1)
  })

  it('takes words of the person’s own', async () => {
    const { fake } = asked()
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    expect(host.findAll('own-words-0')).toHaveLength(0)
    await host.press('own-0')
    expect(host.prop('send-words', 'enabled')).toBe(false)
    await host.type('own-words-0', 'Two weeks, then tell me')
    await host.press('send-words')
    await host.settle()
    expect(sent(host)[0]).toMatchObject({ answers: [{ header: 'Overlap', other: 'Two weeks, then tell me' }] })
  })

  it('can leave it to the agent', async () => {
    const { fake, question } = asked()
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    await host.press('let-decide')
    await host.settle()
    expect(sent(host)).toEqual([{ ticket_id: 't1', comment_id: question.id, dismissed: true, user: 'user' }])
    expect(host.findAll({ type: 'Text', text: 'You let it decide' }).length).toBeGreaterThan(0)
  })

  it('several questions are chosen, then sent together; the ones left alone go as skipped', async () => {
    const { fake } = asked([
      OVERLAP,
      { header: 'Where', question: 'Where is it said?', options: ['Docs', 'Email', 'Chat'], multi_select: true },
      { header: 'Name', question: 'What is the header called?' },
    ])
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    expect(host.prop('send-answers', 'enabled')).toBe(false)
    await host.press('option-0-0')
    await host.press('option-0-1')
    await host.press('option-1-0')
    await host.press('option-1-2')
    expect(sent(host)).toEqual([])
    // Several can be chosen in boxes of the host, which show the ones that are.
    const boxes = host.findAll({ type: 'Checkbox' }, { within: host.find('question').id })
    expect(boxes.map((b) => [b.props?.a11yLabel, !!b.props?.checked])).toEqual([
      ['Docs', true],
      ['Email', false],
      ['Chat', true],
    ])
    expect(host.prop('option-0-0', 'selected')).not.toBe(true)
    expect(host.prop('option-0-1', 'selected')).toBe(true)
    expect(host.prop('send-answers', 'text')).toBe('Send 2 answers, skip the rest')
    // A question without options has its field at once.
    await host.type('own-words-2', 'x-signature')
    expect(host.prop('send-answers', 'text')).toBe('Send the answers')
    await host.type('own-words-2', '')
    await host.press('send-answers')
    await host.settle()
    expect(sent(host)[0].answers).toEqual([
      { header: 'Overlap', choice: '30 days' },
      { header: 'Where', choices: ['Docs', 'Chat'] },
      { header: 'Name', skipped: true },
    ])
    expect(host.prop('ended', 'text')).toBe('You answered: 30 days; Docs, Chat')
  })

  it('one taken back while it is read says so, in its place, and keeps nothing to touch', async () => {
    const { fake, question } = asked()
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    fake.settleAsk(question, 'withdrawn', '')
    await fake.told()
    expect(host.findAll('option-0-0')).toHaveLength(0)
    expect(host.findAll({ type: 'Text', text: 'The question was taken back' }).length).toBeGreaterThan(0)
    // Opened again, it is only in the conversation.
    await host.back()
    await host.tick(500)
    await openCard(host, 'in_progress', 't1')
    expect(host.findAll('question-over')).toHaveLength(0)
    expect(talkOf(host).some((r) => r.text === 'The question was taken back')).toBe(true)
  })

  it('an end this app has no word for is over, and nobody is said to have answered it', async () => {
    const { fake, question } = asked()
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    fake.settleAsk(question, 'handed_over', 'Overlap: 7 days')
    await fake.told()
    expect(host.findAll('option-0-0')).toHaveLength(0)
    expect(host.findAll({ type: 'Text', text: 'The question is closed: 7 days' }).length).toBeGreaterThan(0)
    expect(talkOf(host).some((r) => r.text === 'The question is closed: 7 days')).toBe(true)
  })

  it('a refusal stays on the card with what was chosen, and the ticket is read again', async () => {
    const { fake } = asked([OVERLAP, OVERLAP])
    fake.overrides['question::answer'] = () => {
      throw new HostError('invocation_failed', 'question/conflict: already answered by expiry')
    }
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    await host.press('option-0-0')
    await host.press('send-answers')
    await host.settle()
    expect(host.prop('refused', 'text')).toBe("Your answer didn't go: It stopped waiting and went on by itself")
    expect(host.prop('option-0-0', 'selected')).toBe(true)
    expect(host.prop('send-answers', 'enabled')).toBe(true)
    expect(host.toasts).toEqual([])
    await host.tick(400)
    await host.settle()
    // Once to see whether the answer there is this one, once for what the ticket says now.
    expect(callsOf(host, 'ticket::get')).toHaveLength(3)
  })

  it('an answer the agent didn’t get says so, and what to do about it', async () => {
    const { fake, question } = asked()
    fake.overrides['question::answer'] = () => ({
      outcome: 'not_delivered',
      comment: fake.settleAsk(question, 'not_delivered', 'Overlap: 30 days', 'user'),
    })
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    await host.press('option-0-1')
    await host.settle()
    expect(host.prop('ended', 'text')).toBe("You answered: 30 days. The agent had stopped waiting and didn't get it")
    expect(shown(host, 'unheard')).toBe(true)
    expect(host.prop('unheard', 'text')).toContain('Write to the agent in the conversation')
    // The card says it: a toast would say it again, over the card's own buttons.
    expect(host.toasts).toEqual([])
    // The conversation keeps saying it.
    expect(talkOf(host).at(-1)?.text).toBe("30 days\n\n*The agent had stopped waiting and didn't get it.*")
  })

  it('an answer the engine never answered for, that did arrive, is shown as given', async () => {
    const { fake, question } = asked()
    fake.overrides['question::answer'] = () => {
      fake.settleAsk(question, 'answered', 'Overlap: 30 days', 'user')
      throw unanswered()
    }
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    await host.press('option-0-1')
    await host.settle()
    await host.tick(400)
    await host.settle()
    expect(host.toasts).toEqual([])
    expect(host.prop('ended', 'text')).toBe('You answered: 30 days')
    expect(shown(host, 'unheard')).toBe(false)
    expect(sent(host)).toHaveLength(1)
  })

  it('one that nobody knows about gives the choice back and says so, not that it didn’t go', async () => {
    for (const how of [unanswered(), new HostError('invocation_failed', 'invocation timed out')]) {
      const { fake } = asked()
      fake.overrides['question::answer'] = () => {
        throw how
      }
      const { host } = await start({ fake })
      await openCard(host, 'in_progress', 't1')
      await host.press('option-0-1')
      await host.settle()
      expect(host.prop('refused', 'text')).toBe(
        "It isn't known whether your answer arrived. The question is still open: you can answer again.",
      )
      expect(host.findAll('option-0-1')).toHaveLength(1)
      delete fake.overrides['question::answer']
      await host.press('option-0-1')
      await host.settle()
      expect(host.prop('ended', 'text')).toBe('You answered: 30 days')
    }
  })

  it('an outcome the app doesn’t know is no news: the ticket says how the question ended', async () => {
    for (const answer of [{}, { outcome: null }, { outcome: 'parked' }, null]) {
      // It arrived.
      const { fake, question } = asked()
      fake.overrides['question::answer'] = () => {
        fake.settleAsk(question, 'not_delivered', 'Overlap: 30 days', 'user')
        return answer
      }
      const { host } = await start({ fake })
      await openCard(host, 'in_progress', 't1')
      await host.press('option-0-1')
      await host.settle()
      await host.tick(400)
      await host.settle()
      expect(shown(host, 'unheard')).toBe(true)
      expect(sent(host)).toHaveLength(1)

      // It didn't, or the ticket doesn't have it yet.
      const { fake: other } = asked()
      other.overrides['question::answer'] = () => answer
      const { host: again } = await start({ fake: other })
      await openCard(again, 'in_progress', 't1')
      await again.press('let-decide')
      await again.settle()
      expect(again.prop('refused', 'text')).toBe(
        "It isn't known whether your answer arrived. The question is still open: you can answer again.",
      )
      expect(again.toasts).toEqual([])
      expect(again.findAll('ended')).toEqual([])
    }
  })

  it('the ticket was left before the engine answered: a toast says how it went', async () => {
    const outcomes = [
      ['reject', "KAN-1: It isn't known whether your answer arrived."],
      ['resolve', 'KAN-1: 30 days'],
    ] as const
    for (const [how, words] of outcomes) {
      const { fake } = asked()
      fake.hold('question::answer')
      const { host } = await start({ fake })
      await openCard(host, 'in_progress', 't1')
      await host.press('option-0-1')
      await host.back()
      await host.tick(500)
      if (how === 'reject') fake.waiting('question::answer')[0].reject(unanswered())
      else fake.release('question::answer')
      await host.settle()
      expect(host.toasts).toHaveLength(1)
      expect(host.toasts[0].text).toContain(words)
    }
  })

  it('answered again after nobody knew, and the first had arrived: it is still your answer', async () => {
    for (const page of ['ticket', 'board'] as const) {
      const { fake, question } = asked()
      let tries = 0
      fake.overrides['question::answer'] = () => {
        if (++tries === 1) throw unanswered()
        fake.deaf = true
        fake.settleAsk(question, 'answered', 'Overlap: 30 days', 'user')
        throw new HostError('invocation_failed', 'question/conflict: already answered by kanban')
      }
      const { host } = await start({ fake })
      if (page === 'ticket') await openCard(host, 'in_progress', 't1')
      for (let i = 0; i < 2; i++) {
        if (page === 'ticket') await host.press('option-0-1')
        else await touch(host, 1)
        await host.settle()
      }
      if (page === 'ticket') expect(host.prop('ended', 'text')).toBe('You answered: 30 days')
      else expect(host.toasts.at(-1)).toEqual({ text: 'KAN-1: 30 days', kind: 'success' })
      expect(JSON.stringify(host.toasts)).not.toContain('somewhere else')
    }
  })

  it('another answer after nobody knew, and the first had arrived: the first is said, and the other words stay', async () => {
    for (const page of ['ticket', 'board'] as const) {
      const { fake, question } = asked()
      let tries = 0
      fake.overrides['question::answer'] = () => {
        if (++tries === 1) throw unanswered()
        fake.deaf = true
        fake.settleAsk(question, 'answered', 'Overlap: 30 days', 'user')
        throw new HostError('invocation_failed', 'question/conflict: already answered by kanban')
      }
      const { host } = await start({ fake })
      if (page === 'board') {
        for (const i of [1, 0]) {
          await touch(host, i)
          await host.settle()
        }
        expect(host.toasts.at(-1)).toEqual({ text: 'KAN-1: 30 days', kind: 'success' })
        continue
      }
      await openCard(host, 'in_progress', 't1')
      await host.press('option-0-1')
      await host.settle()
      await host.press('own-0')
      await host.type('own-words-0', 'Two weeks')
      await host.press('send-words')
      await host.settle()
      expect(host.prop('ended', 'text')).toBe('You answered: 30 days')
      expect(host.prop('kept', 'text')).toBe('You wrote: Two weeks')
      expect(JSON.stringify(host.toasts)).not.toContain('somewhere else')
    }
  })

  it('an answer that was refused is not taken for the one somebody else gave later', async () => {
    const { fake, question } = asked()
    fake.overrides['question::answer'] = () => {
      throw new HostError('invocation_failed', 'the board is locked')
    }
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    await host.press('option-0-1')
    await host.settle()
    fake.settleAsk(question, 'answered', 'Overlap: 30 days', 'tech-lead')
    await fake.told()
    expect(host.prop('ended', 'text')).toBe('Tech Lead answered: 30 days')
  })

  it('it was answered with something else meanwhile: that is what is said', async () => {
    const { fake, question } = asked()
    fake.overrides['question::answer'] = () => {
      fake.settleAsk(question, 'answered', 'Overlap: 7 days', 'control-plane')
      throw new HostError('invocation_failed', 'question/conflict: already answered by control-plane')
    }
    const { host } = await start({ fake })
    await touch(host, 1)
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe('KAN-1: It was already answered somewhere else')
    expect(card(host)).toMatchObject({ kind: 0 })
  })

  it('words that were sent and landed late don’t come back as words to keep', async () => {
    const { fake, question } = asked()
    fake.overrides['question::answer'] = () => {
      throw unanswered()
    }
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    await host.press('own-0')
    await host.type('own-words-0', 'Two weeks, then tell me')
    await host.press('send-words')
    await host.settle()
    expect(host.prop('refused', 'text')).toContain("It isn't known")
    expect(host.prop('own-words-0', 'value')).toBe('Two weeks, then tell me')
    fake.settleAsk(question, 'answered', 'Overlap: Two weeks, then tell me', 'user')
    await fake.told()
    expect(host.prop('ended', 'text')).toBe('You answered: Two weeks, then tell me')
    expect(host.findAll('kept')).toHaveLength(0)
  })

  it('words typed for a question that ends elsewhere move to the comment', async () => {
    const { fake, question } = asked()
    const { host } = await start({ fake })
    await openCard(host, 'in_progress', 't1')
    await host.type('composer', 'By the way.')
    await host.press('own-0')
    await host.type('own-words-0', 'Two weeks, then tell me')
    fake.settleAsk(question, 'answered', 'Overlap: 7 days')
    await fake.told()
    expect(host.prop('kept', 'text')).toBe('You wrote: Two weeks, then tell me')
    await host.press('keep-words')
    expect(host.prop('composer', 'value')).toBe('By the way.\n\nTwo weeks, then tell me')
    expect(host.findAll('kept')).toHaveLength(0)
  })

  it('two agents asking on one ticket: both stand there, each answered by itself', async () => {
    const { fake } = asked()
    fake.ask('KAN-1', { header: 'Go', question: 'Ship it?', options: ['Yes', 'No'] }, { author: 'backend-engineer' })
    const { host } = await start({ fake })
    expect(card(host)).toMatchObject({ line: 'How long do both keys work?' })
    await openCard(host, 'in_progress', 't1')
    const [first, second] = host.findAll('question')
    expect(second).toBeTruthy()
    const yes = host.findAll('option-0-0', { within: second.id })[0]
    await host.press(yes.id)
    await host.settle()
    expect(sent(host)[0]).toMatchObject({ answers: [{ header: 'Go', choice: 'Yes' }] })
    expect(host.findAll('question').map((n) => n.id)).toEqual([first.id])
  })

  it('a question in another script, with a very long option, is shown whole', async () => {
    const long = 'أبقِ المفتاحين يعملان معًا شهرًا كاملًا ثم أوقف القديم بعد أن تخبر كل من يستقبل'
    const { fake } = asked({ header: 'مدة', question: 'كم من الوقت يعمل المفتاحان؟', options: [long, 'لا'] })
    const { host } = await start({ fake })
    expect(card(host)).toMatchObject({ opens: true, line: 'كم من الوقت يعمل المفتاحان؟' })
    await openCard(host, 'in_progress', 't1')
    expect(host.findAll({ type: 'Text', text: long })).toHaveLength(1)
    expect(itemOf(host, '@talk')).toBeTruthy()
  })
})
