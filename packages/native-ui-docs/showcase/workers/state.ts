import { acme, start as open } from '../../../../state/native-ui/test/fake'
import type { Sim, Stage } from '../stage'

const STATUS = ['paid', 'pending', 'shipped']

export async function start(): Promise<Sim> {
  const { fake, host } = await open({ fake: acme(), page: null })
  const scope = [...fake.scopes.keys()][0]
  const keys = [...(fake.scopes.get(scope)?.keys() ?? [])]
  let n = 0
  const write = () => {
    n += 1
    const key = keys[(n * 7) % keys.length]
    const old = fake.scopes.get(scope)?.get(key)
    const next =
      old && typeof old === 'object' && !Array.isArray(old)
        ? { ...old, status: STATUS[n % STATUS.length], updated: n }
        : { status: STATUS[n % STATUS.length] }
    return fake.write(scope, key, next, 'shop::checkout')
  }
  return {
    stage: host as unknown as Stage,
    acts: [
      { label: 'Another worker writes', run: write },
      {
        label: 'A new key',
        run: () => {
          n += 1
          return fake.write(scope, `new-${n}`, { status: 'paid', total: 64.5 + n }, 'shop::checkout')
        },
      },
    ],
    beat: { every: 4000, run: write },
  }
}
