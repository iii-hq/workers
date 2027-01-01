/* A folder named in a chat, from the request to the tree. The worker looks at
   the path first; what follows is done in an effect, so it uses the page as it
   is then, not as it was when the folder was asked for. */

import type { Host } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { type FlatTree, workspaceValidate } from './coder'
import { type FolderAnswer, folderOpening } from './folder-opening'

interface Page {
  host: Host
  root: string | null
  tree: FlatTree | null
  showHidden: boolean
  setShowHidden: (show: boolean) => void
  /** Unfold a folder of the current root in the tree. */
  reveal: (rel: string) => void
  /** Browse another folder. `onFailed`: the worker no longer says yes to it. */
  changeRoot: (path: string, onFailed: (error: unknown) => void) => void
  openFile: (path: string) => void
  /** Bring the place where the notice stands into sight. */
  showNotice: () => void
}

interface Pending {
  path: string
  answer: FolderAnswer
  /** What the page showed when hidden files were switched on for this folder. */
  before?: { root: string; tree: FlatTree | null }
}

export interface FolderOpener {
  open: (path: string) => void
  /** Something newer was asked for: forget the folder and its notice. */
  forget: () => void
  /** Why the folder could not be opened. */
  notice: string | null
}

const problemOf = (error: unknown): FolderAnswer => ({ problem: errorMessage(error), code: errorCode(error) })

export function useFolderOpening(page: Page): FolderOpener {
  const { host, root, tree, showHidden } = page
  const [pending, setPending] = useState<Pending | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const seqRef = useRef(0)
  const pageRef = useRef(page)
  pageRef.current = page

  const forget = useCallback(() => {
    seqRef.current += 1
    setPending(null)
    setNotice(null)
  }, [])
  const open = useCallback(
    (path: string) => {
      forget()
      const seq = seqRef.current
      const settle = (answer: FolderAnswer) => {
        if (seqRef.current === seq) setPending({ path, answer })
      }
      workspaceValidate(host, path).then(
        (found) => settle({ path: found.path }),
        (error: unknown) => settle(problemOf(error)),
      )
    },
    [host, forget],
  )

  useEffect(() => {
    if (pending === null || root === null) return
    const { setShowHidden, reveal, changeRoot, openFile, showNotice } = pageRef.current
    const { path, answer, before } = pending
    if (before !== undefined && before.root !== root) {
      // The page went to another folder meanwhile: it stays there.
      setPending(null)
      return
    }
    const outcome = folderOpening(answer, root, showHidden)
    if (outcome.open === 'tree' && outcome.showHidden) {
      // Asked once: the page's own state follows.
      if (before !== undefined) return
      setPending({ path, answer, before: { root, tree } })
      setShowHidden(true)
      return
    }
    // The tree is being listed anew, with hidden files.
    if (before !== undefined && (tree === null || tree === before.tree)) return
    setPending(null)
    if (outcome.open === 'nothing') {
      setNotice(`${path}: ${outcome.why}`)
      showNotice()
    } else if (outcome.open === 'file') openFile(path)
    else if (outcome.open === 'root') {
      const seq = seqRef.current
      changeRoot(outcome.path, (error) => {
        if (seqRef.current === seq) setPending({ path, answer: problemOf(error) })
      })
    } else reveal(outcome.rel)
  }, [pending, root, tree, showHidden])

  return { open, forget, notice }
}
