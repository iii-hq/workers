import cloudflare from '../../../../../judge/assets/marks/cloudflare.svg?raw'
import github from '../../../../../judge/assets/marks/github.svg?raw'
import laya from '../../../../../judge/assets/marks/laya.svg?raw'
import typesafe from '../../../../../judge/assets/marks/typesafe.svg?raw'
import commandCode from '../../../../../provider-command-code/assets/icon.svg?raw'
import deepseek from '../../../../../provider-deepseek/assets/icon.svg?raw'
import llamacpp from '../../../../../provider-llamacpp/assets/icon.svg?raw'
import sarvam from '../../../../../provider-sarvam/assets/icon.svg?raw'
import { BLACK_WHITE, both, type Logo } from './types'

/**
 * The model services and judges neither T3 Code nor the ACP registry has a
 * logo for. A provider's file is the one its worker declares (`icon_svg`), so
 * a change to it changes the worker too.
 */
export const SERVICE_LOGOS = {
  'command-code': { svg: commandCode, fill: BLACK_WHITE },
  deepseek: { svg: deepseek, fill: both('#4d6bfe') },
  llamacpp: { svg: llamacpp, fill: BLACK_WHITE },
  sarvam: { svg: sarvam, fill: BLACK_WHITE },
  cloudflare: { svg: cloudflare, fill: both('#f38020') },
  github: { svg: github, fill: BLACK_WHITE },
  laya: { svg: laya, fill: both('#2a78d6') },
  typesafe: { svg: typesafe, fill: both('#e551ba') },
} satisfies Record<string, Logo>
