import { useSyncExternalStore } from 'react'
import {
  isAllowed,
  onScriptAnswers,
  type ProjectScript,
  type ScriptProject,
} from '@/lib/project-scripts'

/** Whether the script runs without a question in this browser; it follows a yes
    that is given or taken back, also in another tab. */
export function useScriptAllowed(
  project: ScriptProject | undefined,
  script: ProjectScript | undefined,
): boolean {
  const read = () =>
    project !== undefined && script !== undefined && isAllowed(project, script)
  return useSyncExternalStore(onScriptAnswers, read, read)
}
