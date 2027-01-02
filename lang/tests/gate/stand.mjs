// A worker that gives the same answer to each of its functions, in the place of one that is not under test: SERVES says them.
import { connect } from './wire.mjs';
const serves = JSON.parse(process.env.SERVES);
await (await connect(process.env.NAME)).serves(Object.fromEntries(Object.entries(serves).map(([id, answer]) => [id, () => answer])));
