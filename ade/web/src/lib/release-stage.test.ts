import { describe, expect, it } from 'vitest'
import {
  releaseStage,
  stageIcon,
  stageOfVersion,
  versionsLine,
} from './release-stage'

describe('stageOfVersion', () => {
  it.each([
    ['1.18.4', null],
    ['v1.18.4', null],
    ['1.18.4+build.7', null],
    ['1.18.4+dev', 'dev'],
    ['1.19.0-rc.1+dev', 'dev'],
    ['0.28.1-alpha.4', 'alpha'],
    ['0.28.1-beta.1', 'beta'],
    ['0.28.2-rc.1', 'rc'],
    ['0.28.2-rc1', 'rc'],
    ['0.13.0-next.1', 'preview'],
    ['0.13.0-1', 'preview'],
    ['latest', null],
    ['', null],
    [undefined, null],
  ])('%s is %s', (version, stage) => {
    expect(stageOfVersion(version)).toBe(stage)
  })
})

describe('releaseStage', () => {
  it('is nothing while no version is known, and for two stable ones', () => {
    expect(releaseStage({ devPage: false })).toBeNull()
    expect(
      releaseStage({ devPage: false, ade: '1.18.4', engine: '0.28.2' }),
    ).toBeNull()
  })

  it('takes the least finished of the ADE and the engine', () => {
    expect(
      releaseStage({ devPage: false, ade: '1.18.4', engine: '0.28.2-rc.1' }),
    ).toBe('rc')
    expect(
      releaseStage({
        devPage: false,
        ade: '1.19.0-rc.1',
        engine: '0.28.1-alpha.4',
      }),
    ).toBe('alpha')
  })

  it('is dev for a page from Vite, whatever runs behind it', () => {
    expect(releaseStage({ devPage: true, ade: '1.18.4' })).toBe('dev')
  })
})

it('names the versions that are known', () => {
  expect(versionsLine({ devPage: false })).toBe('')
  expect(
    versionsLine({ devPage: false, ade: '1.18.4', engine: '0.28.2-rc.1' }),
  ).toBe('ADE 1.18.4 · engine 0.28.2-rc.1')
})

it('keeps the plain icon for a stable release', () => {
  expect(stageIcon(null)).toBe('./icons/icon.svg')
  expect(stageIcon('dev')).toBe('./icons/icon-blueprint.svg')
  expect(stageIcon('alpha')).toBe('./icons/icon-night.svg')
  expect(stageIcon('rc')).toBe('./icons/icon-sunrise.svg')
})
