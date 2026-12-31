/**
 * Storage's own pages, in work: the wall (Latest, Buckets, inside a bucket), folders, a file and the bucket editor.
 *
 * Not published. `pnpm run screens` builds them into dist-screens/, and only a debug build of the worker started with
 * `III_STORAGE_SCREENS=<that directory>` serves them, with an app in its descriptor (src/native_ui.rs).
 */
import { defineApp } from '@iii-dev/native-ui'
import { file, hasPages } from './message'
import { BucketPage } from './pages/bucket'
import { EditorPage } from './pages/editor'
import { FilePage } from './pages/file'
import { FindPage } from './pages/find'
import { FolderPage } from './pages/folder'
import { RootPage } from './pages/root'

/** What the pages are drawn by, written here and nowhere else: the worker's descriptor reads it (src/native_ui.rs). */
const CATALOG = 12

hasPages(CATALOG)
defineApp({
  catalog: CATALOG,
  pages: {
    root: RootPage,
    bucket: BucketPage,
    folder: FolderPage,
    file: FilePage,
    find: FindPage,
    editor: { component: EditorPage, modal: true },
  },
  messages: [file],
})
