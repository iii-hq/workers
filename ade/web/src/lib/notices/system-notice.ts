/**
 * The operating system's notices. From T3 Code
 * (apps/web/src/components/ThreadNotificationCoordinator.tsx and
 * threadNotifications.ts at 72387102edd). Copyright (c) 2026 T3 Tools Inc.,
 * MIT: see ade/NOTICE.
 *
 * Changed for iii: a browser only, so no badge; news has a tag of its own (the
 * window that closes the older one may not be the one that shows the newer),
 * and only new words for the same news take its place; what needs the person
 * stays until it is settled.
 */

import type { Notice } from './harness'
import { goesByItself } from './shown-notice'

const TAG_HASH_OFFSET_BASIS = 0xcbf29ce484222325n
const TAG_HASH_PRIME = 0x100000001b3n
const TAG_HASH_MASK = 0xffffffffffffffffn

/** Windows drops notices with a long tag. */
function noticeTag(key: string): string {
  let hash = TAG_HASH_OFFSET_BASIS
  for (let index = 0; index < key.length; index += 1) {
    hash ^= BigInt(key.charCodeAt(index))
    hash = (hash * TAG_HASH_PRIME) & TAG_HASH_MASK
  }
  return hash.toString(16).padStart(16, '0')
}

interface Up {
  notice: Notice
  /** The news it is about: other words for it make no second banner. */
  key: string
  body: string | undefined
  notification: Notification
}

export class SystemNotices {
  private readonly up = new Map<string, Up>()

  /** `false` where the browser won't. */
  show(
    { notice, key, body }: Omit<Up, 'notification'>,
    title: string,
    on: { shown: () => void; click: () => void },
  ): boolean {
    const old = this.up.get(notice.id)
    if (old?.key === key) this.up.delete(notice.id)
    else this.close(notice.id)
    try {
      const windows = /win/i.test(navigator.platform)
      const notification = new Notification(title, {
        ...(body ? { body } : {}),
        tag: noticeTag(key),
        silent: true,
        // Windows drops clicks after a toast moves into Notification Center.
        requireInteraction: !goesByItself(notice) || windows,
      })
      this.up.set(notice.id, { notice, key, body, notification })
      notification.addEventListener('show', on.shown)
      notification.addEventListener('close', () => {
        if (this.up.get(notice.id)?.notification === notification)
          this.up.delete(notice.id)
      })
      notification.addEventListener('click', () => {
        this.close(notice.id)
        on.click()
      })
      return true
    } catch {
      old?.notification.close()
      // Some browsers expose Notification but reject desktop presentation.
      return false
    }
  }

  isUp(id: string): boolean {
    return this.up.has(id)
  }

  /** Those that say in which chat it is. */
  named(): Notice[] {
    return [...this.up.values()]
      .filter(({ body }) => body)
      .map(({ notice }) => notice)
  }

  close(id: string): void {
    const entry = this.up.get(id)
    this.up.delete(id)
    entry?.notification.close()
  }

  /** Closes them all and answers which were up. */
  closeAll(): Notice[] {
    const notices = [...this.up.values()].map(({ notice }) => notice)
    for (const { id } of notices) this.close(id)
    return notices
  }
}
