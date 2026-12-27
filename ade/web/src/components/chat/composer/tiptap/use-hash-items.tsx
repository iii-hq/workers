import { useState } from 'react'
import {
  type MentionCandidate,
  mentionDetail,
  mentionKey,
  mentionName,
  paginateMentions,
  rankMentions,
} from '@/lib/mention-search'
import {
  isPullRequestNumber,
  matchPullRequests,
  type PullRequestHit,
} from '@/lib/pull-request-search'
import type { MenuSection } from '../../lexical/FlipMenu'
import {
  FileGlyph,
  MentionRow,
  MoreRow,
  PullRequestMenuRow,
  pullRequestState,
} from '../../lexical/MentionRow'
import { useFileSearch } from '../../lexical/use-file-search'
import type { ComposerFilesHost } from '../host'
import type { MenuContent, MenuItem } from './menu-content'
import type { ComposerTrigger } from './trigger'
import { usePullRequests } from './use-pull-requests'

const FILES: MenuSection = { key: 'files', label: 'Files and folders' }
const PULLS: MenuSection = { key: 'pulls', label: 'Pull requests' }

/**
 * What `#` lists: files and folders of the chat's folder, and the pull
 * requests of its repository, which go into the text as their address. They
 * come first for a number, and behind the files for words.
 */
export function useHashItems(
  trigger: ComposerTrigger | null,
  { search, searchPullRequests }: ComposerFilesHost,
): MenuContent {
  const query = trigger?.kind === 'file' ? trigger.query : null
  // A bare `#` is no search: it would list the whole folder.
  const { files, answered } = useFileSearch(search, query || null)
  const pulls = usePullRequests(searchPullRequests, query)
  const [page, setPage] = useState({ query, count: 0 })
  const shown = page.query === query ? page.count : 0
  if (query === null) return { items: [] }

  const { visible, remaining } = paginateMentions(
    query ? rankMentions(query, [], files) : [],
    shown,
  )
  const fileItems = visible.flatMap(fileItem)
  if (remaining > 0) {
    fileItems.push({
      key: 'more',
      row: <MoreRow remaining={remaining} />,
      pick: () => setPage({ query, count: shown + 1 }),
      grows: true,
    })
  }
  const hits = matchPullRequests(query, pulls)
  const fit = searchPullRequests
    ? fitOf(query, hits, {
        searched: !search || answered === query,
        found: fileItems.length > 0,
      })
    : undefined
  const pullItems = hits.map(pullItem)
  if (pullItems.length === 0) {
    return { items: fileItems, title: FILES.label, fit }
  }
  if (fileItems.length === 0)
    return { items: pullItems, title: PULLS.label, fit }
  const titled = (section: MenuSection, items: MenuItem[]) =>
    items.map((item) => ({ ...item, section }))
  const filesPart = titled(FILES, fileItems)
  const pullsPart = titled(PULLS, pullItems)
  return {
    items: isPullRequestNumber(query)
      ? [...pullsPart, ...filesPart]
      : [...filesPart, ...pullsPart],
    fit,
  }
}

/**
 * Enter takes the pull request whose number was typed, not one that only
 * starts like it, nor a file: `fixes #12.` can be an issue. Behind a bare `#`
 * nothing is meant yet. For words it waits for the files, which go first, and
 * then stays on its row.
 */
function fitOf(
  query: string,
  hits: PullRequestHit[],
  files: { searched: boolean; found: boolean },
): MenuContent['fit'] {
  if (query === '') return 'close'
  if (isPullRequestNumber(query.replace(/[.,;:!?]+$/, ''))) {
    return hits[0]?.number === Number(query) ? 'name' : 'close'
  }
  // Those of the letters before are shown meanwhile, and one of them can be meant.
  return files.searched || files.found ? 'name' : 'close'
}

function fileItem(candidate: MentionCandidate): MenuItem[] {
  if (candidate.kind !== 'file') return []
  const text = {
    name: `${mentionName(candidate)}${candidate.isDir ? '/' : ''}`,
    detail: mentionDetail(candidate),
  }
  return [
    {
      key: mentionKey(candidate),
      row: <MentionRow icon={<FileGlyph path={candidate.path} />} {...text} />,
      text,
      pick: `#file(${candidate.path}) `,
    },
  ]
}

function pullItem(pull: PullRequestHit): MenuItem {
  return {
    key: `pull:${pull.number}`,
    row: <PullRequestMenuRow pull={pull} />,
    text: {
      name: `#${pull.number} ${pull.title}`,
      detail: pullRequestState(pull),
    },
    pick: `${pull.url} `,
  }
}
