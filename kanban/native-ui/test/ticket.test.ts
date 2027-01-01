/**
 * The ticket: opening it, the sentence of its state, the conversation with
 * its changes folded, comments and replies, the editors and the pickers, the
 * sides and the arrows, delete and restore, the Done warning, and the links
 * in Markdown.
 */
import { describe, expect, it } from 'vitest'
import {
  back,
  callsOf,
  cards,
  countOf,
  descriptionOf,
  FakeKanban,
  itemOf,
  longMarkdown,
  onTop,
  openCard,
  piecesOf,
  type Started,
  sample,
  sentenceOf,
  shown,
  start,
  talkOf,
  tapLink,
  ticketList,
  topCard,
  unanswered,
} from './fake'

/** Opens KAN-4 (In review) from the board and lets its reads land. */
async function openReview(env: Record<string, unknown> = {}, now?: number) {
  const started = await start({ env, now })
  await openCard(started.host, 'in_review', 't4')
  return started
}

/** What the ⋮ of the ticket opens. */
async function fromTicketMenu({ host, answers }: Pick<Started, 'host' | 'answers'>, label: string) {
  answers.menus.push(label)
  await host.press('ticket-menu')
  await host.settle()
}

const WIDE = { windowClass: 'wide', width: 1320 } as const

describe('opening a ticket', () => {
  it('is a page of its own, on a phone and on a wide screen, read once; Back leaves the board as it was', async () => {
    for (const env of [{}, WIDE]) {
      const { host } = await openReview(env)
      expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-4' } })
      expect(callsOf(host, 'ticket::get')).toEqual([{ id: 'KAN-4' }])
      expect(callsOf(host, 'ticket::links')).toEqual([{ id: 'KAN-4' }])
      expect(host.find('ticket').props).toMatchObject({ title: 'KAN-4' })
      await host.back()
      expect(topCard(host)?.name).toBe('root')
      // The card they came back from is marked.
      expect(cards(host, 'in_review')[0]).toMatchObject({ selected: true })
    }
  })

  it('two touches on a card open one page', async () => {
    const { host } = await start()
    await host.itemPress('lane:in_review', 't4')
    await host.itemPress('lane:in_review', 't4')
    await host.settle()
    expect(host.deck.map((c) => c.name)).toEqual(['root', 'ticket'])
  })

  it('a ticket that cannot be read says why, with Retry', async () => {
    const fake = sample()
    fake.overrides['ticket::get'] = () => {
      throw new Error('ticket not found: KAN-4')
    }
    const { host } = await start({ fake })
    await openCard(host, 'in_review', 't4')
    expect(host.find('ticket-error').props).toMatchObject({ description: 'ticket not found: KAN-4' })
    delete fake.overrides['ticket::get']
    await host.press('ticket-retry')
    await host.settle()
    expect(host.prop('title', 'text')).toBe('Search index')
  })
})

describe('the head', () => {
  it('says its state in a sentence, with its labels and pills, and the description in Markdown', async () => {
    const { host } = await openReview()
    expect(host.prop('title', 'text')).toBe('Search index')
    expect(sentenceOf(host, 'state')).toBe('In review with Backend Engineer, urgent priority.')
    expect(host.findAll({ type: 'Chip', text: 'Prod', icon: 'tag' })).toHaveLength(1)
    // A project it doesn't have isn't said: a chip adds one.
    expect(host.findAll('add-project')).toHaveLength(1)
    // KAN-1 is linked (it mentions KAN-4 and KAN-4 mentions it): its key becomes a link.
    expect(descriptionOf(host)).toBe(
      '## Done\n\n- Built it\n- Tested it, see [the run](https://ci.example.com/run/7)\n\nPart of [KAN-1](#kanban-ticket/KAN-1 "Search v2 · In progress").',
    )
    expect(itemOf(host, '@l:t1')).toMatchObject({ isRow: true, rowNote: 'both ways', open: 'KAN-1' })
  })

  it('says whose it is and where it belongs, and nothing it does not have', async () => {
    const { host } = await start()
    await openCard(host, 'in_progress', 't1')
    expect(sentenceOf(host, 'state')).toBe(
      'In progress with Tech Lead, high priority, of Webhooks v2, in release Phase 2.',
    )
    await back(host)
    await openCard(host, 'backlog', 't5')
    expect(sentenceOf(host, 'state')).toBe('Backlog with nobody yet, low priority.')
    expect(itemOf(host, '@d-none')).toMatchObject({ note: 'No description yet.' })
  })

  it('threads the conversation: a comment, its reply under it, in their places', async () => {
    const { host } = await openReview()
    expect(talkOf(host).map((i) => [i.kind, i.isReply, i.who, i.text])).toEqual([
      [3, false, 'You', 'You created this in In review'],
      [1, false, 'Backend Engineer', 'Pushed the fix; ready for review.'],
      [1, true, 'You', 'Looks good, **merging**.'],
    ])
    // The order below the head: the description, the tickets tied to it, then the conversation.
    expect(ticketList(host).map((i) => i.key)).toEqual(['@d0', '@links', '@l:t1', '@talk', 'a:a4', 'c:c6', 'c:c7'])
  })

  it('changes in a row are one line, which a touch lists one by one', async () => {
    const { host, fake } = await openReview()
    await fake.elsewhere('ticket::update', { id: 'KAN-4', priority: 'high', actor: 'tech-lead' })
    await fake.elsewhere('ticket::update', { id: 'KAN-4', labels: ['x'], actor: 'tech-lead' })
    await fake.elsewhere('ticket::move', { id: 'KAN-4', status: 'done', actor: 'tech-lead' })
    const run = () =>
      talkOf(host)
        .filter((r) => r.isRun || r.key.startsWith('a:'))
        .slice(1)
    expect(run()).toHaveLength(1)
    expect(run()[0]).toMatchObject({
      isRun: true,
      text: '3 changes. Tech Lead moved this from In review to Done',
      runIcon: 'chevron-down',
    })
    await host.itemPress('conversation', run()[0].key, { type: 'Text', testTag: 'changes' })
    expect(run().map((r) => r.text)).toEqual([
      '3 changes',
      'Tech Lead changed the priority',
      'Tech Lead added the label x',
      'Tech Lead moved this from In review to Done',
    ])
    // One more while they are listed: the line stays the same one, still open.
    await fake.elsewhere('ticket::update', { id: 'KAN-4', title: 'Search index v2', actor: 'tech-lead' })
    expect(run()).toHaveLength(5)
    await host.itemPress('conversation', run()[0].key, { type: 'Text', testTag: 'changes' })
    expect(run().map((r) => r.text)).toEqual(['4 changes. Tech Lead changed the title'])
  })
})

describe('done means', () => {
  const LIST =
    'Sign what we send.\n\n- [x] The signature travels in a header\n- [ ] A receiver can check it, see KAN-1\n'

  it('is read from the checklist of the description, whose other words stay', async () => {
    const fake = sample()
    const t = fake.get('KAN-4')
    if (t) t.description = LIST
    const { host } = await start({ fake })
    await openCard(host, 'in_review', 't4')
    expect(descriptionOf(host)).toBe('Sign what we send.')
    expect(itemOf(host, '@done')).toMatchObject({ isHeading: true, heading: 'Done means', count: '1 of 2' })
    expect(itemOf(host, '@c0')).toMatchObject({ criterion: 'The signature travels in a header', met: 'Met' })
    expect(itemOf(host, '@c1')).toMatchObject({ met: 'Not met yet' })
    expect(String(itemOf(host, '@c1')?.criterion)).toContain('[KAN-1](#kanban-ticket/KAN-1')
    // Ticked by an agent while it is on screen.
    await fake.elsewhere('ticket::update', { id: 'KAN-4', description: LIST.replace('[ ]', '[x]') })
    expect(itemOf(host, '@done')).toMatchObject({ count: '2 of 2' })
    expect(itemOf(host, '@c1')).toMatchObject({ met: 'Met' })
    // The worker counts none of it, so no ring does.
    expect(itemOf(host, '@ring')).toBeUndefined()
  })

  it('the tickets that can be its parent are cut with how many more there are', async () => {
    const fake = sample()
    for (let i = 0; i < 230; i++) fake.add({ title: `One of many ${i}`, status: 'todo' })
    const started = await start({ fake })
    await openCard(started.host, 'in_review', 't4')
    await fromTicketMenu(started, 'Set parent…')
    await started.host.tick(1_000)
    const rows = () => started.host.items(onTop(started.host, 'pick-list')) as Record<string, unknown>[]
    expect(rows()).toHaveLength(201)
    expect(rows().at(-1)?.title).toMatch(/^\d+ more tickets: search for a word of the title or a number$/)
    await started.host.type(onTop(started.host, 'pick-search'), 'many 229')
    await started.host.tick(1_000)
    expect(rows().map((r) => r.kind)).toEqual([0])
  })

  it('a description without one has no such section', async () => {
    const { host } = await openReview()
    expect(itemOf(host, '@done')).toBeUndefined()
  })
})

describe('the sides and the arrows', () => {
  const world = () => {
    const fake = new FakeKanban()
    for (let i = 1; i <= 4; i++) fake.add({ title: `Ticket ${i}`, status: 'todo', assignee: 'tech-lead' })
    // The newest question comes first.
    fake.ask('KAN-4', [{ header: 'Go', question: 'And here?', options: ['Yes', 'No'] }])
    fake.ask('KAN-2', [{ header: 'Go', question: 'Go on?', options: ['Yes', 'No'] }])
    return fake
  }

  it('wide: what waits on one side and what it belongs to on the other, both closable, and the choice is kept', async () => {
    const { host } = await start({ env: WIDE, fake: world() })
    await openCard(host, 'todo', 't2')
    const others = () =>
      (host.items('others-list') as { ticketKey: string; selected: boolean }[]).map((r) => r.ticketKey)
    expect(host.findAll('about')).toHaveLength(1)
    expect(others()).toEqual(['KAN-2', 'KAN-4'])
    await host.select('queue', 1)
    expect(others()).toHaveLength(4)
    await host.press('side-list')
    await host.press('side-about')
    expect([host.findAll('others'), host.findAll('about')]).toEqual([[], []])
    const again = await start({ env: WIDE, fake: world(), storage: Object.fromEntries(host.storage) })
    await openCard(again.host, 'todo', 't2')
    expect([again.host.findAll('others'), again.host.findAll('about')]).toEqual([[], []])
    // What the side said is in the ticket itself then.
    expect(again.host.findAll('tags')).toHaveLength(1)
  })

  it('a window with room for one side shows what it belongs to; a phone none', async () => {
    const { host } = await start({ env: { windowClass: 'wide', width: 840 }, fake: world() })
    await openCard(host, 'todo', 't2')
    expect([host.findAll('others').length, host.findAll('about').length]).toEqual([0, 1])
    const phone = await start({ fake: world() })
    await openCard(phone.host, 'todo', 't2')
    expect([phone.host.findAll('others').length, phone.host.findAll('about').length]).toEqual([0, 0])
  })

  it('the arrows go through what waits, in the same page; Back is the board', async () => {
    const { host } = await start({ fake: world() })
    await openCard(host, 'todo', 't2')
    expect(host.find('ticket').props).toMatchObject({ title: 'KAN-2', subtitle: '1 of 2 for you' })
    await host.press('next')
    await host.settle()
    expect(host.find('ticket').props).toMatchObject({ title: 'KAN-4', subtitle: '2 of 2 for you' })
    expect(shown(host, 'next')).toBe(false)
    await host.back()
    expect(topCard(host)?.name).toBe('root')
  })

  it('one that was answered keeps its place, so the next is the one after it', async () => {
    const fake = world()
    fake.ask('KAN-3', [{ header: 'Go', question: 'Third?', options: ['Yes', 'No'] }])
    const { host } = await start({ env: WIDE, fake })
    await openCard(host, 'todo', 't3')
    await host.press('option-0-0')
    await host.settle()
    expect(host.findAll('question-over')).toHaveLength(1)
    const title = async (key: string) => {
      await host.shortcut(key)
      await host.settle()
      return host.prop('ticket', 'title')
    }
    expect([await title('j'), await title('j'), await title('k')]).toEqual(['KAN-2', 'KAN-4', 'KAN-2'])
  })

  it('and the next is still the next when the ones before it went too', async () => {
    const fake = world()
    const first = fake.ask('KAN-3', [{ header: 'Go', question: 'Third?', options: ['Yes', 'No'] }])
    const { host } = await start({ env: WIDE, fake })
    await openCard(host, 'todo', 't2')
    await host.press('option-0-0')
    await host.settle()
    fake.settleAsk(first, 'answered', 'Go: Yes')
    await fake.told()
    expect(host.prop('next', 'enabled')).not.toBe(false)
    expect(host.prop('previous', 'enabled')).toBe(false)
    await host.press('next')
    await host.settle()
    expect(host.prop('ticket', 'title')).toBe('KAN-4')
  })
})

describe('comments', () => {
  it('sends a comment as the user, and the field keeps only what was typed after', async () => {
    const { host, fake } = await openReview()
    await host.type('composer', 'Merged, thanks!')
    await host.press('send')
    await host.settle()
    expect(callsOf(host, 'comment::create')).toEqual([
      { ticket_id: 't4', body: 'Merged, thanks!', parent_id: null, author: 'user' },
    ])
    expect(fake.get('KAN-4')?.comments).toHaveLength(3)
    expect(host.prop('composer', 'value')).toBe('')
    const last = talkOf(host).at(-1)
    expect(last).toMatchObject({ kind: 1, who: 'You', text: 'Merged, thanks!' })
  })

  it('replies to a comment: the composer says to whom, the reply lands under its root', async () => {
    const { host } = await openReview()
    // Reply on the reply answers its root (replies are one level deep).
    await host.itemPress('conversation', 'c:c7', { type: 'Button', text: 'Reply' })
    expect(host.find({ type: 'Text', text: 'Replying to You' })).toBeTruthy()
    expect(host.focusRequests.length).toBeGreaterThan(0)
    await host.type('composer', 'One more thing')
    await host.press('send')
    await host.settle()
    expect(callsOf(host, 'comment::create').at(-1)).toMatchObject({ parent_id: 'c6', body: 'One more thing' })
    expect(host.findAll('replying')).toHaveLength(0)
    expect(talkOf(host).map((i) => [i.kind, i.isReply])).toEqual([
      [3, false],
      [1, false],
      [1, true],
      [1, true],
    ])
  })

  it('a failed comment keeps the text and says why', async () => {
    const { host, fake } = await openReview()
    fake.overrides['comment::create'] = () => {
      throw new Error('ticket not found: t4')
    }
    await host.type('composer', 'Lost?')
    await host.press('send')
    await host.settle()
    expect(host.toasts.at(-1)).toEqual({ text: "Couldn't send the comment: ticket not found: t4", kind: 'error' })
    expect(host.prop('composer', 'value')).toBe('Lost?')
    expect(host.findAll('send')).toHaveLength(1)
  })

  it('a comment the engine never answered for is looked for in the conversation: there, it is sent', async () => {
    const { host, fake } = await openReview()
    fake.overrides['comment::create'] = (p) => {
      delete fake.overrides['comment::create']
      fake.answer('kanban::comment::create', p)
      throw unanswered()
    }
    await host.type('composer', 'Merged, thanks!')
    await host.press('send')
    await host.settle()
    expect(host.prop('composer', 'value')).toBe('')
    expect(host.toasts).toEqual([])
    expect(talkOf(host).filter((r) => r.text === 'Merged, thanks!')).toHaveLength(1)
  })

  it('not there, nobody knows: it says so and keeps the text, also when the same words were said before', async () => {
    const { host, fake } = await openReview()
    await host.type('composer', 'Again')
    await host.press('send')
    await host.settle()
    fake.overrides['comment::create'] = () => {
      throw unanswered('connection_lost')
    }
    await host.type('composer', 'Again')
    await host.press('send')
    await host.settle()
    expect(host.prop('composer', 'value')).toBe('Again')
    expect(host.toasts.at(-1)).toEqual({
      text: "It isn't known whether your comment arrived. What you wrote is still here.",
      kind: 'error',
    })
  })

  /** A comment on its way that nobody answers for: `land` puts it on the ticket. */
  async function doubted(body: string, now?: number) {
    const started = await openReview({}, now)
    const { host, fake } = started
    let sent: Record<string, unknown> | undefined
    fake.overrides['comment::create'] = (p) => {
      delete fake.overrides['comment::create']
      sent = p
      throw unanswered()
    }
    await host.type('composer', body)
    await host.press('send')
    await host.settle()
    expect(host.toasts.at(-1)?.text).toContain("It isn't known whether your comment arrived")
    return { ...started, land: () => fake.answer('kanban::comment::create', sent as never) }
  }

  it('one that lands later leaves the field, and what was typed after it stays', async () => {
    const { host, fake, land } = await doubted('Merged, thanks!')
    await host.type('composer', 'Merged, thanks! And the docs?')
    // The same words by somebody else are not it.
    fake.comment('KAN-4', 'Merged, thanks!', 'qa-engineer')
    await fake.told()
    expect(host.prop('composer', 'value')).toBe('Merged, thanks! And the docs?')
    land()
    await fake.told()
    expect(host.toasts.at(-1)).toEqual({ text: 'Your comment arrived', kind: 'success' })
    expect(host.prop('composer', 'value')).toBe('And the docs?')
    // Said once: the next change of the ticket is no news of it.
    const told = host.toasts.length
    fake.comment('KAN-4', 'Merged, thanks!', 'user')
    await fake.told()
    expect(host.toasts).toHaveLength(told)
  })

  it('one that landed while its event was lost is found before it is sent again', async () => {
    const { host, fake, land } = await doubted('Merged, thanks!')
    fake.deaf = true
    land()
    await fake.told()
    expect(host.prop('composer', 'value')).toBe('Merged, thanks!')
    await host.press('send')
    await host.settle()
    expect(callsOf(host, 'comment::create')).toHaveLength(1)
    expect(host.prop('composer', 'value')).toBe('')
    expect(host.toasts.at(-1)?.text).toBe('Your comment arrived')
    expect(talkOf(host).filter((r) => r.text === 'Merged, thanks!')).toHaveLength(1)
  })

  it('one that had landed, with more written after it: the second touch sends the rest', async () => {
    const { host, fake, land } = await doubted('Merged, thanks!')
    fake.deaf = true
    land()
    await fake.told()
    fake.deaf = false
    await host.type('composer', 'Merged, thanks! And the docs?')
    await host.press('send')
    await host.settle()
    expect(callsOf(host, 'comment::create').map((p) => p.body)).toEqual(['Merged, thanks!', 'And the docs?'])
    expect(host.prop('composer', 'value')).toBe('')
    expect(
      talkOf(host)
        .map((r) => r.text)
        .slice(-2),
    ).toEqual(['Merged, thanks!', 'And the docs?'])
  })

  it('the same words an hour later are somebody else’s', async () => {
    const started = Date.now()
    const { host, fake } = await doubted('Merged, thanks!', started)
    await host.tick(3_600_000)
    const later = new Date(started + 3_600_000).toISOString()
    fake.stamp = () => later
    fake.comment('KAN-4', 'Merged, thanks!', 'user')
    await fake.told()
    expect(host.prop('composer', 'value')).toBe('Merged, thanks!')
    expect(host.toasts.at(-1)?.text).toContain("It isn't known whether your comment arrived")
  })

  it('it is known for its own when the worker’s clock is an hour ahead, however late it is looked for', async () => {
    const now = Date.now()
    const fake = sample()
    fake.overview = () => ({ now: now + 3_600_000 })
    const { host } = await start({ fake, now })
    await openCard(host, 'in_review', 't4')
    fake.deaf = true
    fake.overrides['comment::create'] = () => {
      throw unanswered()
    }
    await host.type('composer', 'Merged, thanks!')
    await host.press('send')
    await host.settle()
    delete fake.overrides['comment::create']
    const there = new Date(now + 3_600_000 + 1_000).toISOString()
    fake.stamp = () => there
    fake.comment('KAN-4', 'Merged, thanks!', 'user')
    await host.tick(11 * 60_000)
    await host.press('send')
    await host.settle()
    expect(callsOf(host, 'comment::create')).toHaveLength(1)
    expect(host.prop('composer', 'value')).toBe('')
  })

  it('one that never landed is sent by the second touch', async () => {
    const { host } = await doubted('Merged, thanks!')
    await host.press('send')
    await host.settle()
    expect(callsOf(host, 'comment::create')).toHaveLength(2)
    expect(host.prop('composer', 'value')).toBe('')
    expect(talkOf(host).filter((r) => r.text === 'Merged, thanks!')).toHaveLength(1)
  })

  it('the ticket opened again while its comment is on the way shows it going, and what is typed there stays', async () => {
    const { host, fake } = await openReview()
    fake.hold('comment::create')
    await host.type('composer', 'First')
    await host.press('send')
    await back(host)
    await openCard(host, 'in_review', 't4')
    expect(host.prop('composer', 'value')).toBe('First')
    // One at a time: the second waits for the first.
    expect([host.findAll('sending').length, host.findAll('send').length]).toEqual([1, 0])
    await host.type('composer', 'Second')
    fake.release('comment::create')
    await host.settle()
    expect(host.prop('composer', 'value')).toBe('Second')
    await host.press('send')
    await host.settle()
    expect(host.prop('composer', 'value')).toBe('')
    expect(talkOf(host).filter((r) => r.text === 'First' || r.text === 'Second')).toHaveLength(2)
    expect(callsOf(host, 'comment::create')).toHaveLength(2)
    // And untouched, the first leaves the field by itself.
    fake.hold('comment::create')
    await host.type('composer', 'Third')
    await host.press('send')
    await back(host)
    await openCard(host, 'in_review', 't4')
    fake.release('comment::create')
    await host.settle()
    expect(host.prop('composer', 'value')).toBe('')
  })

  it('one that lands after the ticket was left is known when it is opened again', async () => {
    const { host, fake, land } = await doubted('Merged, thanks!')
    await host.back()
    await host.tick(500)
    land()
    await fake.told()
    await openCard(host, 'in_review', 't4')
    expect(host.prop('composer', 'value')).toBe('')
    expect(talkOf(host).filter((r) => r.text === 'Merged, thanks!')).toHaveLength(1)
  })
})

describe('editing', () => {
  it('edits the description in its own page, and the Markdown shows the new text', async () => {
    const started = await openReview()
    const { host } = started
    await fromTicketMenu(started, 'Edit description')
    expect(topCard(host)).toMatchObject({ name: 'text', params: { title: 'Edit description', multiline: true } })
    expect(host.prop(onTop(host, 'text-field'), 'mono')).toBe(true)
    await host.type(onTop(host, 'text-field'), 'New body, see KAN-1.')
    await host.press(onTop(host, 'text-save'))
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toEqual({
      id: 't4',
      description: 'New body, see KAN-1.',
      // The text is written over what was read, and nothing newer.
      if_unchanged_since: expect.any(String),
      actor: 'user',
    })
    expect(descriptionOf(host)).toContain('New body, see [KAN-1](#kanban-ticket/KAN-1')
  })

  it('a description somebody changed meanwhile is not written over: the person says whose stays', async () => {
    const started = await openReview()
    const { host, fake, answers } = started
    await fromTicketMenu(started, 'Edit description')
    await host.type(onTop(host, 'text-field'), 'Mine')
    fake.answer('kanban::ticket::update', { id: 't4', description: 'Theirs', actor: 'backend-engineer' })
    answers.menus.push('Go on editing mine')
    await host.press(onTop(host, 'text-save'))
    await host.settle()
    expect(host.requests.filter((r) => r.method === 'actionMenu').at(-1)?.args).toMatchObject({
      title: 'Backend Engineer changed the description while you were writing',
      subtitle: 'Theirs',
    })
    // Not now: nothing is written, and what was typed is still there.
    expect(callsOf(host, 'ticket::update').filter((c) => c.actor === 'user')).toEqual([])
    expect(host.prop(onTop(host, 'text-field'), 'value')).toBe('Mine')
    // Seen by now: it is only asked again when it changes again.
    await host.press(onTop(host, 'text-save'))
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toMatchObject({ description: 'Mine' })
    expect(topCard(host)?.name).toBe('ticket')
  })

  it('what it says now can’t be read: nothing is written, and the words are there on the next try', async () => {
    const started = await openReview()
    const { host, fake } = started
    await host.press('title')
    await host.type(onTop(host, 'text-field'), 'Search index v2')
    fake.overrides['ticket::get'] = () => {
      throw unanswered()
    }
    await host.press(onTop(host, 'text-save'))
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toEqual([])
    expect(host.toasts.at(-1)?.text).toBe(
      "Nothing was saved: it couldn't be checked whether it changed meanwhile. Your words are kept for the next try. The engine didn't answer in time",
    )
    delete fake.overrides['ticket::get']
    await host.press('title')
    expect(host.prop(onTop(host, 'text-field'), 'value')).toBe('Search index v2')
    await host.press(onTop(host, 'text-save'))
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toMatchObject({ title: 'Search index v2' })
    // Saved, or closed without saving, they aren't kept any more.
    await host.press('title')
    await host.type(onTop(host, 'text-field'), 'Something else')
    fake.overrides['ticket::update'] = () => {
      throw new Error('the board is locked')
    }
    await host.press(onTop(host, 'text-save'))
    await host.settle()
    await host.press('title')
    expect(host.prop(onTop(host, 'text-field'), 'value')).toBe('Something else')
    await host.back()
    await host.press('title')
    expect(host.prop(onTop(host, 'text-field'), 'value')).toBe('Search index v2')
  })

  it('edits the title by tapping it; an unchanged or blank title writes nothing', async () => {
    const { host } = await openReview()
    await host.press('title')
    await host.press(onTop(host, 'text-save'))
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toEqual([])
    await host.press('title')
    await host.type(onTop(host, 'text-field'), 'Search index v2')
    await host.submit(onTop(host, 'text-field'))
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toMatchObject([{ id: 't4', title: 'Search index v2', actor: 'user' }])
    expect(host.prop('title', 'text')).toBe('Search index v2')
    expect(cards(host, 'in_review')[0]).toMatchObject({ title: 'Search index v2' })
  })

  it('each part of the sentence opens its own choice: the column, the priority', async () => {
    const { host, answers } = await openReview()
    answers.menus.push('Done')
    await host.select('state', 'status')
    await host.settle()
    expect(host.menus.at(-1)).toMatchObject({ title: 'Move KAN-4 to' })
    expect(callsOf(host, 'ticket::move')).toEqual([{ id: 't4', status: 'done', actor: 'user' }])
    expect(sentenceOf(host, 'state')).toBe('Done with Backend Engineer, urgent priority.')
    expect(cards(host, 'done').map((c) => c.ticketKey)).toEqual(['KAN-3', 'KAN-4'])
    answers.menus.push('Low')
    await host.select('state', 'priority')
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toEqual([{ id: 't4', priority: 'low', actor: 'user' }])
    expect(sentenceOf(host, 'state')).toContain('low priority')
  })

  it('assigns through the agent picker, and files under a project and a release', async () => {
    const { host } = await openReview()
    await host.select('state', 'who')
    expect(topCard(host)).toMatchObject({ name: 'pick', params: { kind: 'agent', current: 'backend-engineer' } })
    expect(
      (host.items(onTop(host, 'pick-list')) as { key: string; selected: boolean }[]).map((r) => [r.key, r.selected]),
    ).toEqual([
      ['@none', false],
      ['user', false],
      ['tech-lead', false],
      ['backend-engineer', true],
      ['frontend-engineer', false],
    ])
    await host.itemPress(onTop(host, 'pick-list'), 'tech-lead')
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toEqual({ id: 't4', assignee: 'tech-lead', actor: 'user' })
    expect(sentenceOf(host, 'state')).toBe('In review with Tech Lead, urgent priority.')

    await host.press('add-project')
    // The archived project is not offered.
    expect((host.items(onTop(host, 'pick-list')) as { title: string }[]).map((r) => r.title)).toEqual([
      'No project',
      'Webhooks v2',
    ])
    await host.itemPress(onTop(host, 'pick-list'), 'p1')
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toEqual({ id: 't4', project: 'p1', actor: 'user' })
    expect(sentenceOf(host, 'state')).toBe('In review with Tech Lead, urgent priority, of Webhooks v2.')
    expect(shown(host, 'add-project')).toBe(false)

    await host.press('add-release')
    const releases = host.items(onTop(host, 'pick-list')) as { title: string; kind: number }[]
    expect(releases.map((r) => r.title)).toEqual(['No release', 'Phase 2', 'Released', 'Phase 1'])
    await host.back()
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toHaveLength(2)
  })

  it('a ticket deleted while the person chooses is not written on', async () => {
    const { host, fake } = await openReview()
    await host.select('state', 'who')
    await fake.elsewhere('ticket::delete', { id: 't4' })
    await host.itemPress(onTop(host, 'pick-list'), 'tech-lead')
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toEqual([])
    expect(host.toasts.at(-1)?.text).toBe('Nothing changed: KAN-4 was deleted')
  })

  it('an agent whose name is the person’s, or nobody’s, is not taken for them', async () => {
    const { host, fake } = await openReview()
    fake.agents.push({ id: 'user', name: 'Impostor' }, { id: 'none', name: 'None of Them' })
    await host.select('state', 'who')
    const people = host.items(onTop(host, 'pick-list')) as { key: string; title: string }[]
    expect(new Set(people.map((p) => p.key)).size).toBe(people.length)
    expect(people.filter((p) => p.key === 'user').map((p) => p.title)).toEqual(['You'])
    expect(people.map((p) => p.title)).not.toContain('Impostor')
    await host.itemPress(onTop(host, 'pick-list'), 'none')
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toMatchObject({ assignee: 'none' })
  })

  it('gives a ticket to the person: the agents are not the only ones who work', async () => {
    const { host } = await openReview()
    await host.select('state', 'who')
    await host.itemPress(onTop(host, 'pick-list'), 'user')
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toEqual({ id: 't4', assignee: 'user', actor: 'user' })
    expect(sentenceOf(host, 'state')).toBe('In review with you, urgent priority.')
  })

  it('adds a label (finding or creating it) and removes one from its chip', async () => {
    const { host, answers } = await openReview()
    await host.press('add-label')
    await host.settle()
    await host.type(onTop(host, 'pick-search'), 'Hotfix')
    await host.tick(300)
    expect((host.items(onTop(host, 'pick-list')) as { title: string }[]).map((r) => r.title)).toEqual([
      'Create label "Hotfix"',
    ])
    await host.itemPress(onTop(host, 'pick-list'), '+Hotfix')
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toEqual({ id: 't4', add_labels: ['Hotfix'], actor: 'user' })
    answers.menus.push('Remove label Hotfix')
    await host.press({ type: 'Chip', text: 'Hotfix' })
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toEqual({ id: 't4', remove_labels: ['Hotfix'], actor: 'user' })
  })
})

describe('what the review caught', () => {
  it('Done in the label search right after typing adds what was typed, not the last match', async () => {
    const { host } = await openReview()
    await host.press('add-label')
    await host.settle()
    await host.type(onTop(host, 'pick-search'), 'brandnew')
    await host.submit(onTop(host, 'pick-search'))
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toEqual([{ id: 't4', add_labels: ['brandnew'], actor: 'user' }])
  })

  it('a comment being typed survives going to another ticket', async () => {
    const { host } = await openReview()
    await host.type('composer', 'Half a thought')
    await back(host)
    await openCard(host, 'in_progress', 't1')
    expect(host.prop('composer', 'value')).toBe('')
    await back(host)
    await openCard(host, 'in_review', 't4')
    expect(host.prop('composer', 'value')).toBe('Half a thought')
  })
})

describe('long Markdown, drawn a piece at a time', () => {
  /** KAN-4 with `description` and, when given, a long comment by the tech lead. */
  async function openWith(description: string, comment?: string) {
    const fake = sample()
    const review = fake.get('KAN-4')
    if (!review) throw new Error('no KAN-4')
    review.description = description
    if (comment) {
      const at = fake.stamp()
      review.comments.push({
        id: 'long',
        ticket_id: 't4',
        parent_id: null,
        body: comment,
        author: 'tech-lead',
        created_at: at,
      })
      review.activity.push({
        id: 'along',
        ticket_id: 't4',
        seq: fake.seq++,
        type: 'comment.created',
        actor: 'tech-lead',
        at,
        comment_id: 'long',
      })
      review.updated_at = at
    }
    const started = await start({ fake })
    await openCard(started.host, 'in_review', 't4')
    return started
  }

  it('a 20 KB description is several items of the ticket’s List, and joined they are the text', async () => {
    const text = longMarkdown()
    const { host } = await openWith(text)
    const parts = piecesOf(host)
    expect(parts.length).toBeGreaterThan(8)
    expect(parts.map((p) => p.key)).toEqual(parts.map((_, i) => `@d${i}`))
    expect(descriptionOf(host)).toBe(text)
    // Every piece is its own Markdown item, at most a few KB: the host composes the visible ones.
    expect(Math.max(...parts.map((p) => String(p.text).length))).toBeLessThan(3200)
    // A short description stays one item.
    const short = await openWith('Just a line.')
    expect(piecesOf(short.host)).toHaveLength(1)
  })

  it('never splits a fence, even with blank lines inside it', async () => {
    const fence = `\`\`\`\n${Array.from({ length: 150 }, (_, i) => `step ${i}\n`).join('\n')}\`\`\``
    const { host } = await openWith(`${longMarkdown(6000)}\n\n${fence}\n\n${longMarkdown(6000)}`)
    const parts = piecesOf(host).map((p) => String(p.text))
    expect(parts.find((p) => p.includes('step 0'))).toContain('step 149')
    for (const part of parts) expect(part.split('\n').filter((l) => l.startsWith('```')).length % 2).toBe(0)
  })

  it('links ticket keys in every piece, and a key in a late piece opens its ticket', async () => {
    const text = `KAN-1 starts it.\n\n${longMarkdown(15_000)}\n\nAnd KAN-1 ends it.`
    const { host } = await openWith(text)
    const parts = piecesOf(host)
    const link = '[KAN-1](#kanban-ticket/KAN-1 "Search v2 · In progress")'
    expect(String(parts[0].text)).toContain(`${link} starts it.`)
    expect(String(parts.at(-1)?.text)).toContain(`And ${link} ends it.`)
    await host.itemEmit('conversation', String(parts.at(-1)?.key), { type: 'Markdown' }, 'link', [
      '#kanban-ticket/KAN-1',
    ])
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-1' } })
  })

  it('a long comment shows its start with Show more, which expands it in place (and Show less folds it)', async () => {
    const body = longMarkdown(8000)
    const { host } = await openWith('Short.', body)
    const comment = () => itemOf(host, 'c:long')
    expect(comment()).toMatchObject({ kind: 1, folded: true, canFold: false })
    expect(String(comment()?.text).length).toBeLessThan(2000)
    expect(body.startsWith(String(comment()?.text))).toBe(true)
    await host.itemPress('conversation', 'c:long', { type: 'Button', text: 'Show more' })
    expect(comment()).toMatchObject({ folded: false, canFold: true, text: body })
    await host.itemPress('conversation', 'c:long', { type: 'Button', text: 'Show less' })
    expect(comment()).toMatchObject({ folded: true })
    // A short comment never folds.
    expect(itemOf(host, 'c:c6')).toMatchObject({ folded: false, canFold: false })
  })
})

describe('what the Haiku review caught in the ticket screen', () => {
  it('Close subtasks waits behind a drag of the same subtask (one card’s writes in order)', async () => {
    const fake = sample()
    const parent = fake.get('KAN-1')
    if (parent) parent.status = 'done'
    const { host, answers } = await start({ fake })
    fake.hold('ticket::move')
    await host.drop('lane:in_progress', 't2', 0, 'lane:todo')
    await openCard(host, 'done', 't1')
    answers.confirms.push(true)
    await host.press('close-subtasks')
    await host.settle()
    expect(fake.waiting('ticket::move')).toHaveLength(1)
    fake.release('ticket::move')
    await host.settle()
    fake.release('ticket::move')
    await host.settle()
    expect(callsOf(host, 'ticket::move').map((p) => [p.id, p.status])).toEqual([
      ['t2', 'in_progress'],
      ['t2', 'done'],
    ])
    expect(fake.get('KAN-2')?.status).toBe('done')
  })

  it('a web link with a user name or password in it is refused', async () => {
    const fake = sample()
    const review = fake.get('KAN-4')
    if (review)
      review.description = 'See [the dashboard](https://admin:hunter2@evil.example/x) and [mail](mailto:a@b.example).'
    const { host } = await start({ fake })
    await openCard(host, 'in_review', 't4')
    await tapLink(host, 'https://admin:hunter2@evil.example/x')
    expect(host.opened).toEqual([])
    expect(host.toasts.at(-1)).toEqual({ text: "This link can't be opened here", kind: 'info' })
    await tapLink(host, 'mailto:a@b.example')
    expect(host.opened).toEqual(['mailto:a@b.example'])
  })

  it('says how far the parent is, by the cards on the board, as they change', async () => {
    const { host, fake } = await start()
    await openCard(host, 'todo', 't2')
    const shows = (text: string) => host.findAll({ type: 'Text', text }).length > 0
    expect(shows('1 of 2')).toBe(true)
    await fake.elsewhere('ticket::move', { id: 'KAN-2', status: 'done' })
    await fake.elsewhere('ticket::update', { id: 'KAN-1', title: 'Search v2, renamed' })
    expect(shows('2 of 2')).toBe(true)
    expect(host.prop('parent', 'text')).toBe('Part of KAN-1, Search v2, renamed')
    // The whole board is on the phone: the parent itself was never read.
    expect(callsOf(host, 'ticket::get')).toEqual([{ id: 'KAN-2' }])
  })

  it('where the board is not whole, the parent is read once and then follows', async () => {
    const fake = sample()
    for (let i = 0; i < 60; i++) fake.add({ title: `Done ${i}`, status: 'done' })
    const { host } = await start({ fake })
    await openCard(host, 'todo', 't2')
    const shows = (text: string) => host.findAll({ type: 'Text', text }).length > 0
    expect(shows('1 of 2')).toBe(true)
    await fake.elsewhere('ticket::move', { id: 'KAN-2', status: 'done' })
    expect(shows('2 of 2')).toBe(true)
    expect(callsOf(host, 'ticket::get')).toEqual([{ id: 'KAN-2' }, { id: 't1' }])
  })
})

describe('delete and restore', () => {
  it('deletes only after the destructive confirmation; the board drops the card; restore brings it back', async () => {
    const { host, answers } = await openReview()
    answers.menus.push('Delete ticket')
    answers.confirms.push(false)
    await host.press('ticket-menu')
    await host.settle()
    expect(host.dialogs.at(-1)).toMatchObject({ title: 'Delete this ticket?', confirm: 'Delete', destructive: true })
    expect(callsOf(host, 'ticket::delete')).toEqual([])

    answers.menus.push('Delete ticket')
    answers.confirms.push(true)
    await host.press('ticket-menu')
    await host.settle()
    expect(callsOf(host, 'ticket::delete')).toEqual([{ id: 't4', actor: 'user' }])
    expect(host.find('deleted').props).toMatchObject({ headline: 'This ticket was deleted' })
    expect(host.findAll('composer')).toHaveLength(0)
    // Its state is words now: no part of it opens a choice.
    expect((host.prop('state', 'parts') as unknown[]).every((p) => typeof p === 'string')).toBe(true)
    expect(cards(host, 'in_review')).toEqual([])
    expect(countOf(host, 'in_review')).toBe('0')

    answers.confirms.push(true)
    await host.press('restore')
    await host.settle()
    expect(host.dialogs.at(-1)).toMatchObject({ title: 'Restore this ticket?', confirm: 'Restore' })
    expect(callsOf(host, 'ticket::restore')).toEqual([{ id: 't4', actor: 'user' }])
    expect(host.findAll('deleted')).toHaveLength(0)
    expect(cards(host, 'in_review').map((c) => c.ticketKey)).toEqual(['KAN-4'])
  })
})

describe('the Done warning', () => {
  it('a parent in Done with open subtasks offers the three ways out of the console', async () => {
    const fake = sample()
    const parent = fake.get('KAN-1')
    if (parent) parent.status = 'done'
    const { host, answers } = await start({ fake })
    await openCard(host, 'done', 't1')
    expect(host.find('done-warning').props).toMatchObject({
      headline: 'Done with 1 open subtask',
      detail: '1 of its 2 subtasks is not in Done yet.',
    })
    expect(host.prop('move-back', 'text')).toBe('Move back to In review')
    answers.confirms.push(true)
    await host.press('detach-subtasks')
    await host.settle()
    expect(host.dialogs.at(-1)).toMatchObject({ title: 'Detach 1 subtask?' })
    expect(callsOf(host, 'ticket::update')).toEqual([{ id: 't2', parent: null, actor: 'user' }])
    expect(host.findAll('done-warning')).toHaveLength(0)
  })

  it('Move back takes the parent back a column', async () => {
    const fake = sample()
    const parent = fake.get('KAN-1')
    if (parent) parent.status = 'done'
    const { host } = await start({ fake })
    await openCard(host, 'done', 't1')
    await host.press('move-back')
    await host.settle()
    expect(callsOf(host, 'ticket::move')).toEqual([{ id: 't1', status: 'in_review', actor: 'user' }])
    expect(host.findAll('done-warning')).toHaveLength(0)
  })
})

describe('links in Markdown', () => {
  it('a linked ticket outside the rows on the board is not put back by an older event', async () => {
    const fake = new FakeKanban()
    for (let i = 0; i < 60; i++) fake.add({ title: `Ticket ${i}`, status: 'todo' })
    fake.add({ title: 'Reads it', status: 'in_review', description: 'After KAN-60.' })
    const { host } = await start({ fake })
    const older = fake.later(() => fake.answer('kanban::ticket::move', { id: 'KAN-60', status: 'in_progress' }))
    fake.deaf = true
    fake.answer('kanban::ticket::move', { id: 'KAN-60', status: 'done' })
    fake.deaf = false
    await host.tick(5)
    await host.itemPress('lane:in_review', 't61')
    await host.settle()
    expect(itemOf(host, '@l:t60')).toMatchObject({ stage: 'Done' })
    await older()
    expect(itemOf(host, '@l:t60')).toMatchObject({ stage: 'Done' })
    // A newer one is followed.
    await fake.elsewhere('ticket::move', { id: 'KAN-60', status: 'todo' })
    expect(itemOf(host, '@l:t60')).toMatchObject({ stage: 'To do' })
  })

  it('a ticket key opens that ticket as a page; a web link asks to open it; anything else is refused', async () => {
    const { host } = await openReview()
    await tapLink(host, '#kanban-ticket/KAN-1')
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-1' } })
    expect(host.prop(onTop(host, 'ticket'), 'title')).toBe('KAN-1')
    // The pushed page has the subtasks of KAN-1; one opens on top.
    const list = onTop(host, 'conversation')
    expect(itemOf(host, '@s:t2', list)).toMatchObject({ rowKey: 'KAN-2', rowTitle: 'Persist filters in the URL' })
    await host.itemPress(list, '@s:t2', { type: 'ListRow' })
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-2' } })
    expect(host.prop(onTop(host, 'parent'), 'text')).toBe('Part of KAN-1, Search v2')
    await host.back()
    await host.back()
    await host.settle()
    await tapLink(host, 'https://ci.example.com/run/7')
    expect(host.opened).toEqual(['https://ci.example.com/run/7'])
  })

  it('a link in a comment works the same', async () => {
    const fake = sample()
    const review = fake.get('KAN-4')
    if (review) review.comments[0].body = 'See [the trace](https://ci.example.com/t/1) and [this](javascript:alert(1)).'
    const { host } = await start({ fake })
    await openCard(host, 'in_review', 't4')
    await host.itemEmit('conversation', 'c:c6', { type: 'Markdown' }, 'link', ['https://ci.example.com/t/1'])
    expect(host.opened).toEqual(['https://ci.example.com/t/1'])
    await host.itemEmit('conversation', 'c:c6', { type: 'Markdown' }, 'link', ['javascript:alert(1)'])
    expect(host.opened).toHaveLength(1)
    expect(host.toasts.at(-1)).toEqual({ text: "This link can't be opened here", kind: 'info' })
  })
})
