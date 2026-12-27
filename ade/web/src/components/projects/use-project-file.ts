import { useEffect, useState } from 'react'
import { type ProjectFile, readProjectFile } from '@/lib/backend/project-file'

interface Read {
  /** The folders it was read for. */
  of: string[]
  file: ProjectFile | null
}

/**
 * The file of the first of these folders that has one, read again whenever they
 * change or `enabled` turns on. It is only a suggestion: when it can't be read,
 * there is none. While the next one is read, the last one stays, unless one of
 * the folders it was read for is gone.
 */
export function useProjectFile(
  folders: readonly string[],
  enabled: boolean,
): ProjectFile | null {
  const [read, setRead] = useState<Read | null>(null)
  const key = enabled && folders.length > 0 ? JSON.stringify(folders) : null
  useEffect(() => {
    if (key === null) {
      setRead(null)
      return
    }
    let isCurrent = true
    const of: string[] = JSON.parse(key)
    readProjectFile(of)
      .catch(() => null)
      .then((file) => {
        if (isCurrent) setRead({ of, file })
      })
    return () => {
      isCurrent = false
    }
  }, [key])
  if (key === null || !read?.of.every((one) => folders.includes(one)))
    return null
  return read.file
}
