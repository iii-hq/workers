// A turn that ends with a JSON value: through a tool of its own, or held to its schema by the provider.
//   node tests/values.mjs <engine> <bin dir of the workers> [scenario ..]
import { run, assert, same, has, text, calls } from './stack.mjs';

const schema = { type: 'object', properties: { city: { type: 'string' }, people: { type: 'integer' } }, required: ['city', 'people'] };
const asked = (s, i) => s.asked[i], output = { type: 'json', schema }, good = { city: 'Bern', people: 134000 };
const strict = (s) => s.t.fn('router::models::supports', async () => ({ supported: true }));

run({
  // The first value does not fit, and the model is told why.
  async submitted(begin) {
    const s = await begin([calls(['a', 'submit_result', { city: 'Bern' }]), calls(['b', 'submit_result', good])]), { session_id } = await s.send({ message: 'Go', options: { output } }), r = await s.end(session_id);
    has(r, { status: 'completed', result: good }, 'the end'); same(s.asked.length, 2, 'asked'); same(asked(s, 0).tools.map((t) => t.name), ['submit_result'], 'the tool'); same(asked(s, 0).tools[0].parameters, schema, 'its schema');
    assert(JSON.stringify(asked(s, 1).messages).includes('`people` is missing'), 'the reason'); same(s.over.at(-1).input.result, good, 'who watches gets the value'); return 'second time right';
  },
  // Words are no value. After some tries the turn fails.
  async words(begin) {
    const s = await begin(Array(9).fill(text('Bern'))), { session_id } = await s.send({ message: 'Go', options: { output, max_validation_retries: 1 } }), r = await s.end(session_id);
    same([r.status, r.failure.code, s.asked.length], ['failed', 'harness.output_contract_invalid', 2], 'the end'); assert(JSON.stringify(asked(s, 1).messages).includes('no submit_result call was made'), 'the reason'); return 'failed';
  },
  async native(begin) {
    const s = await begin([text('{"city":"Bern"}'), text(JSON.stringify(good)), text('Hello')]); await strict(s); const { session_id } = await s.send({ message: 'Go', provider: 'p', options: { output } }), r = await s.end(session_id);
    has(r, { status: 'completed', result: good }, 'the end'); same(asked(s, 0).response_format, { type: 'json', schema }, 'the format'); assert(!asked(s, 0).tools?.length, 'no tool'); assert(JSON.stringify(asked(s, 1).messages).includes('`people` is missing'), 'the reason');
    await s.send({ session_id, message: 'Hi' }); has(await s.end(session_id), { status: 'completed', result: 'Hello' }, 'the next turn'); assert(!asked(s, 2).response_format, 'is free'); return 'held by the provider';
  },
  // A provider that does not take the schema.
  async refused(begin) {
    const s = await begin([{ error: { code: 'router/provider_rejected', kind: 'permanent', message: 'oneOf is not supported' } }, calls(['b', 'submit_result', good])]); await strict(s);
    const { session_id } = await s.send({ message: 'Go', provider: 'p', options: { output } }), r = await s.end(session_id); has(r, { status: 'completed', result: good }, 'the end'); same(asked(s, 1).tools.map((t) => t.name), ['submit_result'], 'the tool'); return 'the tool instead';
  },
}, 48110);
