/**
 * What this browser remembers about notices beyond a page: which ones the
 * person is done with, which ones it rang for, and which system notices a
 * reload closed.
 */

import type { Notice } from './harness'

export type NoticeRef = Pick<Notice, 'id' | 'revision'>

const HELD_KEY = 'iii-notices-held'
const MAX_REMEMBERED = 200

export const noticeRef = ({ id, revision }: NoticeRef): NoticeRef => ({
  id,
  revision,
})
export const noticeKey = ({ id, revision }: NoticeRef): string =>
  `${id}:${revision}`

/** Up to which revision each notice is over, the newest kept. */
export class SettledNotices {
  private readonly until = new Map<string, number>()

  constructor(private readonly max: number) {}

  add({ id, revision }: NoticeRef): void {
    const until = this.until.get(id)
    if (until !== undefined && until >= revision) return
    this.until.delete(id)
    this.until.set(id, revision)
    for (const oldest of this.until.keys()) {
      if (this.until.size <= this.max) return
      this.until.delete(oldest)
    }
  }

  has({ id, revision }: NoticeRef): boolean {
    const until = this.until.get(id)
    return until !== undefined && revision <= until
  }

  entries(): [string, number][] {
    return [...this.until]
  }
}

function parsed(text: string | null): [string, number][] {
  try {
    const list: unknown = JSON.parse(text ?? '[]')
    return Array.isArray(list)
      ? list.filter(
          (entry): entry is [string, number] =>
            Array.isArray(entry) &&
            typeof entry[0] === 'string' &&
            typeof entry[1] === 'number',
        )
      : []
  } catch {
    return []
  }
}

/** What is so for every window of this browser, and after a reload. */
export class RememberedNotices {
  private readonly own = new SettledNotices(MAX_REMEMBERED)

  constructor(
    private readonly window: Window,
    private readonly key: string,
  ) {}

  add(notice: NoticeRef): void {
    this.own.add(notice)
    const all = this.stored()
    all.add(notice)
    try {
      this.window.localStorage.setItem(this.key, JSON.stringify(all.entries()))
    } catch {
      // Storage blocked: the other windows are told, and a reload forgets.
    }
  }

  /** Another window said so, and has written it down. */
  note(notice: NoticeRef): void {
    this.own.add(notice)
  }

  /** Whether it was so for what is new in it, whatever its words are by now. */
  has({ id, news }: Pick<Notice, 'id' | 'news'>): boolean {
    const what = { id, revision: news }
    return this.own.has(what) || this.stored().has(what)
  }

  private stored(): SettledNotices {
    const all = new SettledNotices(MAX_REMEMBERED)
    try {
      const text = this.window.localStorage.getItem(this.key)
      for (const [id, revision] of parsed(text)) all.add({ id, revision })
    } catch {
      // As above.
    }
    return all
  }
}

/** What a page had up, and which one it was. */
interface Held {
  from: string
  held: Set<string>
}

/** For the page that may load in its place. */
export function keepHeld(
  window: Window,
  from: string,
  held: NoticeRef[],
): void {
  try {
    if (held.length > 0)
      window.sessionStorage.setItem(
        HELD_KEY,
        JSON.stringify([from, ...held.map(noticeKey)]),
      )
    else window.sessionStorage.removeItem(HELD_KEY)
  } catch {
    // Storage blocked: the toasts still come back.
  }
}

/** Read once and gone. */
export function takeHeld(window: Window): Held {
  try {
    const text = window.sessionStorage.getItem(HELD_KEY)
    window.sessionStorage.removeItem(HELD_KEY)
    const [from, ...held]: string[] = JSON.parse(text ?? '[""]')
    return { from, held: new Set(held) }
  } catch {
    return { from: '', held: new Set() }
  }
}
