/**
 * Storage's own pages, in work: the wall (Latest, Buckets, inside a bucket), folders, a file and the bucket editor.
 *
 * Not published. `pnpm run screens` builds them into dist-screens/, and only a debug build of the worker started with
 * `III_STORAGE_SCREENS=<that directory>` serves them, with an app in its descriptor (src/native_ui.rs).
 */
import { defineApp } from '@iii-dev/native-ui'
import { file } from './message'
import { BucketPage } from './pages/bucket'
import { EditorPage } from './pages/editor'
import { FilePage } from './pages/file'
import { FindPage } from './pages/find'
import { FolderPage } from './pages/folder'
import { RootPage } from './pages/root'

defineApp({
  catalog: 11,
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
