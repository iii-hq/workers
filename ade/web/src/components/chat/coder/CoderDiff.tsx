import { File } from '@pierre/diffs/react'
import { Chip } from '@/components/chat/sandbox/terminal/Terminal'
import { FileDiff } from '@/components/ui/FileDiff'
import { useTheme } from '@/hooks/use-theme'
import { FILE_DIFF_THEME } from '@/lib/file-diff-theme'

/** Input-derived diff: empty old side for new files. */
export function CoderNewFilePreview({
  path,
  content,
}: {
  path: string
  content: string
}) {
  return (
    <div className="border-b border-border last:border-b-0">
      <FileDiff
        oldFile={{ name: path, contents: '' }}
        newFile={{ name: path, contents: content }}
      />
    </div>
  )
}

/** Overwrite: previous content is not on the wire — show new body only. */
export function CoderOverwritePreview({
  path,
  content,
}: {
  path: string
  content: string
}) {
  const [theme] = useTheme()

  return (
    <div className="border-b border-border last:border-b-0">
      <div className=" border-b border-border px-3 py-2 flex flex-wrap items-center gap-1.5">
        <Chip label="path">{path}</Chip>
        <Chip label="overwrite" className="bg-warn-muted text-warn">
          true
        </Chip>
      </div>
      <File
        file={{ name: path, contents: content }}
        className="[--diffs-font-family:var(--font-code)]"
        options={{ overflow: 'wrap', theme: FILE_DIFF_THEME, themeType: theme }}
      />
    </div>
  )
}
