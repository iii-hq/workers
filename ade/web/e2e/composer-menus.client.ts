/** The page's engine client, answering from made-up lists. */
export * from '../src/lib/iii-client'

const LONG =
  'Reads every change of a branch the way a careful colleague would: what breaks, what is missing, what nobody will understand in a year. Writes down what it found with the place in the code, the worst first, and says plainly when there is nothing to say.'

const skill = (id: string, description: string, source: object) => ({
  id,
  title: id,
  description,
  source,
  modified_at: '',
  disable_model_invocation: false,
})

/** `?skills=300` adds that many more. */
const more = Number(new URLSearchParams(location.search).get('skills') ?? 0)
const MANY = Array.from({ length: more }, (_, i) =>
  skill(`many-${1000 + i}`, LONG, { kind: 'global' }),
)

const ANSWERS: Record<string, () => unknown> = {
  'directory::skills::list': () => ({
    skills: [
      skill('plan', 'Plans a change.', { kind: 'local' }),
      skill('review', LONG, { kind: 'global' }),
      skill('acme/release-notes', LONG, { kind: 'kit', kit: 'acme/writing' }),
      ...MANY,
    ],
  }),
  'directory::skills::get': () => ({
    id: 'review',
    title: 'review',
    body: '# Review\n\n- Read the diff\n- Say what breaks\n\nBe `brief`.\n',
  }),
  'engine::functions::list': () => ({ functions: [] }),
}

export async function getIiiClient() {
  return {
    call: async (id: string) => {
      await new Promise((resolve) => setTimeout(resolve, 150))
      const answer = ANSWERS[id]
      if (!answer) throw new Error(`nobody answers ${id}`)
      return answer()
    },
  }
}
