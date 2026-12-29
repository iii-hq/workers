/** Puts one window's notices together, from the page's parts or a test's. */

import { chatsOnScreen, subscribeChatsOnScreen } from '@/lib/chats-on-screen'
import {
  type CompletionBellKind,
  leaveBellToNotices,
  playBellIfReady,
} from '@/lib/completion-bell'
import { bootEngineId } from '@/lib/engine-storage'
import { oncePerBrowser } from '@/lib/once-per-browser'
import { BrowserWindows } from './browser-windows'
import { type DeskHost, NoticeDesk } from './desk'
import type { NoticesHarness } from './harness'
import {
  getNoticePermission,
  noteNoticesRefused,
  subscribeNoticePermission,
} from './permission'
import { PresenceBeat } from './presence'
import {
  getNoticeSettings,
  noticeDeviceId,
  subscribeNoticeSettings,
} from './settings'

export interface NoticesEnv {
  window: Window
  harness: NoticesHarness
  host: DeskHost
  /** Something covers the chats (the settings). */
  covered: () => boolean
  openChannel: () => BroadcastChannel | null
  chats: () => string[]
  play: (kind: CompletionBellKind) => Promise<boolean>
}

export interface Notices {
  desk: NoticeDesk
  /** `covered` answers something else now. */
  look: () => void
  /** A source is there that was not: everything is asked anew. */
  again: () => void
  stop: () => void
}

/** What a page in the browser has for it. */
export const pageNotices = {
  openChannel: () =>
    typeof BroadcastChannel === 'undefined'
      ? null
      : new BroadcastChannel(`iii-notices:${bootEngineId()}`),
  chats: chatsOnScreen,
  play: playBellIfReady,
}

export function startNotices(env: NoticesEnv): Notices {
  const { window, harness, host } = env
  const deviceId = noticeDeviceId()
  const windows = new BrowserWindows({
    window,
    openChannel: env.openChannel,
    chats: () => (env.covered() ? [] : env.chats()),
  })
  const desk = new NoticeDesk({
    window,
    windows,
    harness,
    deviceId,
    host,
    settings: getNoticeSettings,
    permission: getNoticePermission,
    refused: noteNoticesRefused,
    inUse: () => presence.inUse(),
    used: () => presence.used(),
    touched: () => presence.touched(),
    once: oncePerBrowser,
    play: env.play,
  })
  const presence: PresenceBeat = new PresenceBeat({
    window,
    windows,
    harness,
    deviceId,
    shows: desk.shows,
    mark: desk.mark,
    answered: (open, mark, first) => {
      // From its first answer on the harness says who rings.
      if (first && !harness.leavesTheBell) leaveBellToNotices(true)
      desk.reconcile(open, mark, first)
    },
  })
  const changed = () => {
    desk.refresh()
    presence.changed()
  }
  let here = false
  const leave = () => {
    if (!here) return
    here = false
    presence.leave()
    desk.leave()
  }

  const begin = () => {
    here = true
    // Listen before the first question, or what comes in between is missed.
    const offEvents = harness.onChanged((event) => desk.receive(event))
    const offWindows = windows.start(changed, (message) => {
      presence.heard(message)
      desk.heard(message)
    })
    const offPresence = presence.start()
    let { mode } = getNoticeSettings()
    const offSettings = subscribeNoticeSettings(() => {
      const was = mode
      mode = getNoticeSettings().mode
      // "Off" let go of what waits.
      if (was === 'off' && mode !== 'off') presence.again()
      changed()
    })
    const offPermission = subscribeNoticePermission(changed)
    const offChats = subscribeChatsOnScreen(() => windows.look())
    return () => {
      leave()
      leaveBellToNotices(false)
      for (const off of [
        offEvents,
        offPresence,
        offSettings,
        offPermission,
        offChats,
        offWindows,
      ])
        off()
    }
  }

  let end = begin()
  // Back from the browser's page cache, after it had said goodbye.
  const onShow = (event: PageTransitionEvent) => {
    if (!event.persisted) return
    end()
    end = begin()
  }
  window.addEventListener('pagehide', leave)
  window.addEventListener('pageshow', onShow)
  return {
    desk,
    look: () => windows.look(),
    again: () => presence.again(),
    stop: () => {
      window.removeEventListener('pagehide', leave)
      window.removeEventListener('pageshow', onShow)
      end()
    },
  }
}
