/**
 * The github worker's native app for the iii app: what waits for the person
 * in each repository, one at a time, a repository, a pull request with its
 * artifacts, checks and files, an issue, the widgets, and what the Chat shows
 * where an agent opened or merged a pull request. Published by
 * src/native_ui.rs as github/native.js; it needs catalogue 6 (pictures and
 * videos through the worker, HtmlView, the Chat, page shortcuts).
 *
 * Everything on screen that came from GitHub was written by somebody else:
 * model/text makes Markdown of it, and nothing in it does anything by itself.
 */

import { defineApp } from '@iii-dev/native-ui'
import { pull } from './message'
import { ArtifactPage } from './pages/artifact'
import { FilePage } from './pages/file'
import { ItemPage } from './pages/item'
import { NextPage } from './pages/next'
import { PicturePage } from './pages/picture'
import { RepoPage } from './pages/repo'
import { ReposPage } from './pages/repos'
import { screen } from './ui'
import { agents, built, next, release, repositories, stopped, waiting } from './widgets'

defineApp({
  catalog: 6,
  pages: {
    root: screen(ReposPage, true),
    next: screen(NextPage),
    repo: screen(RepoPage),
    item: screen(ItemPage),
    artifact: screen(ArtifactPage),
    picture: screen(PicturePage),
    file: screen(FilePage),
  },
  // In the gallery's order.
  widgets: { waiting, next, repositories, built, stopped, release, agents },
  messages: [pull],
})
