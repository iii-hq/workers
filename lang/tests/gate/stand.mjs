// A worker that gives the same answer to each of its functions, in the place of one that is not under test: SERVES says them.
// What it observes (OBSERVES, with the args of each) it keeps, and `<name>::heard` gives it.
import { randomUUID } from 'node:crypto';
import { connect } from './wire.mjs';
const name = process.env.NAME, serves = JSON.parse(process.env.SERVES), observes = Object.entries(JSON.parse(process.env.OBSERVES)), heard = [];
const me = await connect(name);
await me.serves({ ...Object.fromEntries(Object.entries(serves).map(([id, answer]) => [id, () => answer])), ...(observes.length && { [`${name}::hear`]: (d) => { heard.push(d); return null; }, [`${name}::heard`]: () => heard }) });
for (const [function_id, args] of observes) me.raw({ type: 'observe', id: randomUUID(), source: { function_id, args }, target: { function_id: `${name}::hear` } });
