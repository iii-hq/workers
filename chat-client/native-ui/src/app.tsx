/**
 * The team chat as a native app for the iii app: the conversations of the person whose machine it is connected to.
 * Published by src/native_ui.rs as chat-client/native.js. It needs catalogue 7, to share and save a file that only the
 * worker can open.
 *
 * Everything is decrypted by the worker, on that machine, and nothing private is kept on the device.
 */
import { defineApp } from '@iii-dev/native-ui'
import { ThreadPage } from './pages/conversation'
import { PicturePage } from './pages/files'
import { MachinesPage } from './pages/machines'
import { ChannelPage, DirectPage, MembersPage } from './pages/new'
import { PersonPage } from './pages/person'
import { PreferencesPage } from './pages/preferences'
import { RootPage } from './pages/root'
import { SearchPage } from './pages/search'
import { LetInPage } from './pages/setup'
import { viewPages } from './views'
import { WhenPage } from './when'

defineApp({
  catalog: 7,
  pages: {
    ...viewPages,
    root: RootPage,
    thread: ThreadPage,
    search: SearchPage,
    picture: PicturePage,
    machines: MachinesPage,
    members: MembersPage,
    person: PersonPage,
    preferences: PreferencesPage,
    'let-in': LetInPage,
    direct: { component: DirectPage, modal: true },
    channel: { component: ChannelPage, modal: true },
    when: { component: WhenPage, modal: true },
  },
})
