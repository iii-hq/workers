import { useEffect, useState } from 'react'
import { type ProjectFile, readProjectFile } from '@/lib/backend/project-file'

/**
 * The file of the first of these folders that has one, read again whenever they
 * change or `enabled` turns on. It is only a suggestion: when it can't be read,
 * there is none. While the next one is read, the last one stays.
 */
export function useProjectFile(
  folders: readonly string[],
  enabled: boolean,
): ProjectFile | null {
  const [file, setFile] = useState<ProjectFile | null>(null)
  const key = enabled && folders.length > 0 ? JSON.stringify(folders) : null
  useEffect(() => {
    if (key === null) {
      setFile(null)
      return
    }
    let isCurrent = true
    readProjectFile(JSON.parse(key))
      .catch(() => null)
      .then((read) => {
        if (isCurrent) setFile(read)
      })
    return () => {
      isCurrent = false
    }
  }, [key])
  return key === null ? null : file
}
