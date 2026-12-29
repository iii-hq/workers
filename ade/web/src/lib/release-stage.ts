/** A build that isn't a stable release, as the console names it. */
export type ReleaseStage = 'dev' | 'alpha' | 'beta' | 'rc' | 'preview'

/** The least finished first: with several versions running, that one counts. */
const LEAST_FINISHED: readonly ReleaseStage[] = [
  'dev',
  'alpha',
  'beta',
  'preview',
  'rc',
]

const LABELS: Record<ReleaseStage, string> = {
  dev: 'Dev',
  alpha: 'Alpha',
  beta: 'Beta',
  rc: 'RC',
  preview: 'Preview',
}

const VERSION = /^v?\d+\.\d+\.\d+(?:-([0-9A-Za-z.-]+))?(?:\+([0-9A-Za-z.-]+))?$/

export interface RunningVersions {
  /** The page comes from Vite, not from a built ADE. */
  devPage: boolean
  /** `1.18.4`, or `1.18.4+dev` for a debug build. */
  ade?: string
  engine?: string
}

/** The stage a version names itself; `null` for a stable or unreadable one. */
export function stageOfVersion(
  version: string | undefined,
): ReleaseStage | null {
  const match = version ? VERSION.exec(version) : null
  if (!match) return null
  const [, prerelease, build] = match
  if (build === 'dev') return 'dev'
  if (!prerelease) return null
  const name = prerelease.toLowerCase().match(/^[a-z]+/)?.[0]
  return name === 'alpha' || name === 'beta' || name === 'rc' ? name : 'preview'
}

export function releaseStage(running: RunningVersions): ReleaseStage | null {
  if (running.devPage) return 'dev'
  const found = [stageOfVersion(running.ade), stageOfVersion(running.engine)]
  return LEAST_FINISHED.find((stage) => found.includes(stage)) ?? null
}

export function stageLabel(stage: ReleaseStage): string {
  return LABELS[stage]
}

/** "ADE 1.18.4 · engine 0.28.1-alpha.4", of what is known. */
export function versionsLine({ ade, engine }: RunningVersions): string {
  return [ade && `ADE ${ade}`, engine && `engine ${engine}`]
    .filter(Boolean)
    .join(' · ')
}

/** Dev is a blueprint; a release candidate stands closer to the day than an alpha. */
export type StageArtName = 'blueprint' | 'night' | 'sunrise'

export function stageArt(stage: ReleaseStage): StageArtName {
  if (stage === 'dev') return 'blueprint'
  return stage === 'rc' ? 'sunrise' : 'night'
}

/** The tab's icon for a stage, from `.github/scripts/iii_mark.py`. */
export function stageIcon(stage: ReleaseStage | null): string {
  return stage ? `./icons/icon-${stageArt(stage)}.svg` : './icons/icon.svg'
}
