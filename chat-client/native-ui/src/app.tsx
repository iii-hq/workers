/**
 * The team chat as a native app for the iii app: the conversations of the person whose machine it is connected to.
 * Published by src/native_ui.rs as chat-client/native.js. It needs catalogue 7, to share and save a file that only the
 * worker can open. What came later it asks for, and does without: the person's own files (11), and the field for
 * messages with what lies over the page (13, see drawn.ts).
 *
 * Everything is decrypted by the worker, on that machine, and nothing private is kept on the device.
 */
import { defineApp } from '@iii-dev/native-ui'
import { BrowsePage } from './pages/browse'
import { PlacePage, ThreadPage } from './pages/conversation'
import { DetailsPage } from './pages/details'
import { PicturePage } from './pages/files'
import { ForwardPage } from './pages/forward'
import { MachinesPage } from './pages/machines'
import { AddPeoplePage, ChannelPage, DirectPage } from './pages/new'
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
    place: PlacePage,
    thread: ThreadPage,
    search: SearchPage,
    picture: PicturePage,
    machines: MachinesPage,
    details: DetailsPage,
    browse: BrowsePage,
    person: PersonPage,
    preferences: PreferencesPage,
    'let-in': LetInPage,
    direct: { component: DirectPage, modal: true },
    channel: { component: ChannelPage, modal: true },
    forward: { component: ForwardPage, modal: true },
    'add-people': { component: AddPeoplePage, modal: true },
    when: { component: WhenPage, modal: true },
  },
})
