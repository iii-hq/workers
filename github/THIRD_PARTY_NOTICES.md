# Third-party notices

The github worker itself is Apache-2.0 (see the repository `LICENSE`).

## T3 Code

`src/webhooks/review_bots.rs` recognizes the notices of review bots by rules
adapted from T3 Code (`apps/server/src/orchestration-v2/pullRequestWatch.ts`),
and `src/webhooks/review_bots_tests.rs` uses its examples.

`src/functions/agent_credits.rs` adapts T3 Code's
`packages/source-control-core/src/server/mergeMessage.ts` and
`docs/sops/items-for-pages/agent-credits.json` includes its test cases.

MIT License

Copyright (c) 2026 T3 Tools Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
