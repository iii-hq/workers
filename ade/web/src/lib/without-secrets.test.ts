import { describe, expect, it } from 'vitest'
import { withoutSecrets } from './without-secrets'

// The scheme of a sample address with a password stands apart, so that no
// line of this file reads as a real sign-in.
const WEB = 'https'
const HTTP = 'http'
const DB_POSTGRES = 'postgres'

describe('withoutSecrets', () => {
  it.each([
    // NAME=value, in every way a shell takes one word
    ['API_KEY=hunter2 make', 'API_KEY=••• make'],
    ["API_KEY='hunter2' make", 'API_KEY=••• make'],
    ['API_KEY="hunt er2" make', 'API_KEY=••• make'],
    ["API_KEY='hunt'er2 make", 'API_KEY=••• make'],
    ['API_KEY=hunt"er2" make', 'API_KEY=••• make'],
    ['API_KEY=hunt\\ er2 make', 'API_KEY=••• make'],
    ["API_KEY='hunt'\\''er 2' make", 'API_KEY=••• make'],
    ["'API_KEY='hunter2 make", "'API_KEY='••• make"],
    ['AWS_SECRET_ACCESS_KEY=hunter2; make', 'AWS_SECRET_ACCESS_KEY=•••; make'],
    ['A=1 DB_PASSWORD=hunter2 B=2 make', 'A=1 DB_PASSWORD=••• B=2 make'],
    ['make apiKey=hunter2&&ls', 'make apiKey=•••&&ls'],
    ['SIGNING_KEY=hunter2 make', 'SIGNING_KEY=••• make'],
    ['secrets=hunter2 access_tokens=a1', 'secrets=••• access_tokens=•••'],
    ['DB_PASS=hunter2 MYSQL_PWD=a1 make', 'DB_PASS=••• MYSQL_PWD=••• make'],
    ['PASSWORD_CONFIRM=hunter2 make', 'PASSWORD_CONFIRM=••• make'],
    ['TLS_PRIVATE_KEY_PEM=hunter2 make', 'TLS_PRIVATE_KEY_PEM=••• make'],
    ['x --password-confirmation hunter2', 'x --password-confirmation •••'],
    // The same inside the quotes of another command: they end the value too
    ["bash -lc 'API_KEY=hunter2 make'", "bash -lc 'API_KEY=••• make'"],
    [
      "bash -lc 'make TOKEN=hunter2' && echo 'done'",
      "bash -lc 'make TOKEN=•••' && echo 'done'",
    ],
    [
      "bash -lc 'API_KEY='\\''hunt er2'\\'' make'",
      "bash -lc 'API_KEY=••• make'",
    ],
    [
      "bash -lc 'export TOKEN='\\''hunter2'\\''' && ls",
      "bash -lc 'export TOKEN=•••' && ls",
    ],
    [
      `bash -lc 'API_KEY='"'"'hunt er2'"'"' make'`,
      "bash -lc 'API_KEY=••• make'",
    ],
    ['bash -lc "API_KEY=\\"hunt er2\\" make"', 'bash -lc "API_KEY=••• make"'],
    [
      `ssh h "bash -c 'make TOKEN=hunter2' && ls 'a'"`,
      `ssh h "bash -c 'make TOKEN=•••' && ls 'a'"`,
    ],
    [
      'docker run -e "API_KEY=hunt er2" -e "B=1" app',
      'docker run -e "API_KEY=•••" -e "B=1" app',
    ],
    [
      `bash -c "env 'DB_PASSWORD=hunt er2' make"`,
      `bash -c "env 'DB_PASSWORD=•••' make"`,
    ],
    [
      "docker run --env='DB_PASSWORD=hunt er2' app",
      "docker run --env='DB_PASSWORD=•••' app",
    ],
    // … with a variable or a command behind the value, in the same quotes
    [
      'curl -d "token=hunter2&channel=$CH" x.dev',
      'curl -d "token=•••&channel=$CH" x.dev',
    ],
    [
      'Running curl -d "token=hunter2&channel=$CH" x.dev',
      'Running curl -d "token=•••&channel=$CH" x.dev',
    ],
    [
      'curl -d "password=hunter2&user=$USER" x',
      'curl -d "password=•••&user=$USER" x',
    ],
    ['make ARGS="--token hunter2 --sha $SHA"', 'make ARGS="--token ••• $SHA"'],
    [
      'EXTRA_ARGS="--password hunter2 --host $HOST" ./run.sh',
      'EXTRA_ARGS="--password ••• $HOST" ./run.sh',
    ],
    [
      'nix-shell --run "TOKEN=hunter2 make $X"',
      'nix-shell --run "TOKEN=••• $X"',
    ],
    [
      'ssh h -t "API_KEY=hunter2 ./deploy.sh $VERSION"',
      'ssh h -t "API_KEY=••• $VERSION"',
    ],
    ['psql -d "password=hunter2 host=$H"', 'psql -d "password=••• host=$H"'],
    [
      'docker run -e "API_KEY=hunt er2 `date`" app',
      'docker run -e "API_KEY=••• `date`" app',
    ],
    [
      'curl -H "Cookie: a=hunt; b=er2; c=$C" x.dev',
      'curl -H "Cookie: ••• c=$C" x.dev',
    ],
    // … which keeps the quotes it stands in when it opened them itself
    [
      'AUTH="Authorization: Bearer $TOKEN"; curl -H "$AUTH" x.dev',
      'AUTH="••• $TOKEN"; curl -H "$AUTH" x.dev',
    ],
    ['x --auth "Bearer $TOKEN" --y', 'x --auth "••• $TOKEN" --y'],
    ['API_KEY="hunter2 $(cat k)" make', 'API_KEY="••• $(cat k)" make'],
    [
      `AUTH="-H 'Authorization: Bearer $TOKEN'" make`,
      `AUTH="'••• $TOKEN'" make`,
    ],
    [
      'bash -lc "API_KEY=\\"hunter2 $X\\" make"',
      'bash -lc "API_KEY=\\"••• $X\\" make"',
    ],
    // --name value
    ['deploy --token hunter2 --dry-run', 'deploy --token ••• --dry-run'],
    ['deploy --token=hunter2 --dry-run', 'deploy --token=••• --dry-run'],
    ['deploy --db-password "hunt er2" x', 'deploy --db-password ••• x'],
    ['deploy --token \\\n  hunter2 x', 'deploy --token \\\n  ••• x'],
    ['curl --oauth2-bearer hunter2 x.dev', 'curl --oauth2-bearer ••• x.dev'],
    // … in quotes of its own, as a list of arguments is written out
    ["deploy '--token' hunter2 x", "deploy '--token' ••• x"],
    ["deploy '--token=hunt er2' x", "deploy '--token=•••' x"],
    [
      "docker run '--env=DB_PASSWORD=hunt er2' app",
      "docker run '--env=DB_PASSWORD=•••' app",
    ],
    // … also behind a search, whose line's end a row folded into a blank
    [
      'grep -q ready log deploy --token hunter2 --now',
      'grep -q ready log deploy --token ••• --now',
    ],
    [
      'rg -l foo src mysql --password hunter2 shop',
      'rg -l foo src mysql --password ••• shop',
    ],
    [
      'Running grep -q a log ./x --api-key "hunt er2"',
      'Running grep -q a log ./x --api-key •••',
    ],
    // … so a search for an option loses the word after it
    ["rg -n -- '--api-key' docs", "rg -n -- '--api-key' •••"],
    // The next line is another command
    ['deploy --token\nrm -rf build', 'deploy --token\nrm -rf build'],
    // curl's sign-in
    ['curl -u me:hunter2 https://x.dev', 'curl -u me:••• https://x.dev'],
    ["curl -u 'me:hunt er2' x.dev", "curl -u 'me:•••' x.dev"],
    ['curl -u "me:hunter2" x.dev', 'curl -u "me:•••" x.dev'],
    [`curl -u 'me:hunt"er2' x.dev`, "curl -u 'me:•••' x.dev"],
    [`curl -u "me:hunt'er2" x.dev`, 'curl -u "me:•••" x.dev'],
    ["curl -u me:'hunt er2' x.dev", 'curl -u me:••• x.dev'],
    ['curl -u me:"hunt er2" x.dev', 'curl -u me:••• x.dev'],
    ['curl -sSu me:hunter2 x.dev', 'curl -sSu me:••• x.dev'],
    ['curl -ume:hunter2 x.dev', 'curl -ume:••• x.dev'],
    ['curl --user=me:hunter2 x.dev', 'curl --user=me:••• x.dev'],
    ['curl --proxy-user me:hunter2 x.dev', 'curl --proxy-user me:••• x.dev'],
    ['curl x.dev -u hunter2:', 'curl x.dev -u •••:'],
    ['curl x.dev -u "hunter2:"', 'curl x.dev -u "•••:"'],
    ['curl -uskU1: x.dev', 'curl -u•••: x.dev'],
    ['curl -u hunter2:x-oauth-basic x.dev', 'curl -u •••:x-oauth-basic x.dev'],
    ["curl '-ume:hunt!er2' x.dev", "curl '-ume:•••' x.dev"],
    ["curl '-ume:hunt er2' x.dev", "curl '-ume:•••' x.dev"],
    ["curl '-u' 'me:hunter2' x.dev", "curl '-u' 'me:•••' x.dev"],
    ['curl "--user=me:hunt er2" x.dev', 'curl "--user=me:•••" x.dev'],
    [
      "bash -lc 'curl '\\''-ume:hunt er2'\\'' x.dev'",
      "bash -lc 'curl '\\''-ume:•••'\\'' x.dev'",
    ],
    [
      `bash -c 'curl -u '"'"'me:hunter2'"'"' x.dev'`,
      `bash -c 'curl -u '"'"'me:•••'"'"' x.dev'`,
    ],
    // … with a quote in it, also inside the quotes of another command
    ["curl -u 'me:hunt'\\''er2' x.dev", "curl -u 'me:•••' x.dev"],
    [
      `bash -c "curl -u 'me:hunt'\\\\''er&2' x.dev"`,
      `bash -c "curl -u 'me:•••' x.dev"`,
    ],
    [
      "bash -c 'curl -u '\\''me:hunt'\\''\\'\\'''\\''er2'\\'' x.dev'",
      "bash -c 'curl -u '\\''me:•••'\\'' x.dev'",
    ],
    // … after quotes, or a line that goes on, that hold what ends a command
    [
      'curl "https://x.dev/?a=1&b=2" -u me:hunter2',
      'curl "https://x.dev/?a=1&b=2" -u me:•••',
    ],
    [
      "bash -lc 'curl '\\''https://x.dev/?a=1&b=2'\\'' -u me:hunter2'",
      "bash -lc 'curl '\\''https://x.dev/?a=1&b=2'\\'' -u me:•••'",
    ],
    ["curl -d 'a;b' -u me:hunter2", "curl -d 'a;b' -u me:•••"],
    [
      'curl -X POST \\\n  -u me:hunter2 x.dev',
      'curl -X POST \\\n  -u me:••• x.dev',
    ],
    ['curl -u \\\n  me:hunter2 x.dev', 'curl -u \\\n  me:••• x.dev'],
    // … or after a command inside the command, or a joined output
    [
      'curl -s $(minikube ip)/api -u me:hunter2 -o x',
      'curl -s $(minikube ip)/api -u me:••• -o x',
    ],
    [
      'curl -s http://`hostname`/a -u me:hunter2',
      'curl -s http://`hostname`/a -u me:•••',
    ],
    [
      'curl $(a "$(b; c)" `d | e`; f) -u me:hunter2',
      'curl $(a "$(b; c)" `d | e`; f) -u me:•••',
    ],
    ['mysql -h $(cat host) -phunter2 a', 'mysql -h $(cat host) -p••• a'],
    ['docker login $(reg) -p hunter2', 'docker login $(reg) -p •••'],
    ['curl x.dev >a 2>&1 -u me:hunter2', 'curl x.dev >a 2>&1 -u me:•••'],
    ['curl x.dev &>a -u me:hunter2', 'curl x.dev &>a -u me:•••'],
    // In backticks, which end the value too
    ['out=`mysql -uroot -phunter2`', 'out=`mysql -uroot -p•••`'],
    ["`mysql -p'hunt er2'` x", '`mysql -p•••` x'],
    ['x=`curl x.dev -u me:hunter2` y', 'x=`curl x.dev -u me:•••` y'],
    ['`deploy --token hunter2`', '`deploy --token •••`'],
    ['Set `API_KEY=hunter2` first', 'Set `API_KEY=•••` first'],
    ['Send `X-Api-Key: hunter2` too', 'Send `X-Api-Key: •••` too'],
    [
      'git commit -m "drop `--token=hunter2` here"',
      'git commit -m "drop `--token=•••` here"',
    ],
    [
      'git commit -m "drop \\`--token=hunter2\\` here"',
      'git commit -m "drop \\`--token=•••\\` here"',
    ],
    [
      'gh pr comment -b "ran \\`curl -u me:hunter2\\` twice"',
      'gh pr comment -b "ran \\`curl -u me:•••\\` twice"',
    ],
    ['curl -u `whoami`:hunter2 x.dev', 'curl -u `whoami`:••• x.dev'],
    // … and an escaped one may be a character like any other
    ["mysql \\` '-phunter2'", "mysql \\` '-p•••'"],
    ['ssh h "mysql \\` -phunter2"', 'ssh h "mysql \\` -p•••"'],
    ['mysql -h \\`a | b\\` -phunter2', 'mysql -h \\`a | b\\` -p•••'],
    ['Set \\`API_KEY=hunter2\\` first', 'Set \\`API_KEY=•••\\` first'],
    ['mysql \\` -phunter2', 'mysql \\` -p•••'],
    ['curl \\` -u me:hunter2', 'curl \\` -u me:•••'],
    // -p where it is a password
    ['mysql -uroot -phunter2 shop', 'mysql -uroot -p••• shop'],
    ["mysqldump -p'hunt er2' shop", 'mysqldump -p••• shop'],
    ['mysql -e "a;b" -phunter2', 'mysql -e "a;b" -p•••'],
    ['docker exec db mysql -phunter2', 'docker exec db mysql -p•••'],
    ['sshpass -p hunter2 ssh -p 22 host', 'sshpass -p ••• ssh -p 22 host'],
    ['sshpass -phunter2 ssh host', 'sshpass -p••• ssh host'],
    ['sshpass -v -p hunter2 ssh host', 'sshpass -v -p ••• ssh host'],
    ['sshpass -P PIN -p hunter2 ssh host', 'sshpass -P PIN -p ••• ssh host'],
    [
      "sshpass -P 'a PIN' -p hunter2 ssh host",
      "sshpass -P 'a PIN' -p ••• ssh host",
    ],
    ['docker login -u me -p hunter2 r.io', 'docker login -u me -p ••• r.io'],
    ['docker login -u me -phunter2', 'docker login -u me -p•••'],
    ['docker login -u me -p=hunter2', 'docker login -u me -p=•••'],
    ["mysql -uroot '-phunt!er2' shop", "mysql -uroot '-p•••' shop"],
    ["mysql -uroot '-phunt er2' shop", "mysql -uroot '-p•••' shop"],
    ["mysql -p' hunter2' shop", 'mysql -p••• shop'],
    ["sshpass '-phunt!er2' ssh host", "sshpass '-p•••' ssh host"],
    ["sshpass '-p' 'hunt er2' ssh host", "sshpass '-p' ••• ssh host"],
    ["docker login -u me '-phunt!er2'", "docker login -u me '-p•••'"],
    // $'…' is a quote as well
    ["mysql $'-phunter2' a", "mysql $'-p•••' a"],
    ["sshpass $'-phunt er2' ssh host", "sshpass $'-p•••' ssh host"],
    ["curl $'-u' $'me:hunt er2' x.dev", "curl $'-u' $'me:•••' x.dev"],
    ["docker run -e $'API_KEY=hunt er2' a", "docker run -e $'API_KEY=•••' a"],
    ["API_KEY=$'hunt er2' make", 'API_KEY=••• make'],
    // Addresses
    [
      'curl "https://x.dev/?token=hunter2&b=1"',
      'curl "https://x.dev/?token=•••&b=1"',
    ],
    [
      `git clone ${WEB}://me:hunter2@x.dev/a`,
      `git clone ${WEB}://me:•••@x.dev/a`,
    ],
    [
      `git clone ${WEB}://me:hunt@er2@x.dev/a`,
      `git clone ${WEB}://me:•••@x.dev/a`,
    ],
    ['git clone https://hunter2@x.dev/a', 'git clone https://•••@x.dev/a'],
    [`curl ${WEB}://hunter2:@x.dev/a`, `curl ${WEB}://•••:@x.dev/a`],
    [
      `git clone ${WEB}://hunter2:x-oauth-basic@x.dev/a`,
      `git clone ${WEB}://•••:•••@x.dev/a`,
    ],
    [
      `git clone ${WEB}://x-access-token:hunter2@x.dev/a`,
      `git clone ${WEB}://x-access-token:•••@x.dev/a`,
    ],
    [
      `psql ${DB_POSTGRES}://me:hunter2@db:5432/a`,
      `psql ${DB_POSTGRES}://me:•••@db:5432/a`,
    ],
    // Headers
    [
      "curl -H 'Authorization: Bearer hunter2' x.dev",
      "curl -H 'Authorization: Bearer •••' x.dev",
    ],
    [
      `curl -H "Authorization: it's hunter2" x.dev`,
      'curl -H "Authorization: •••" x.dev',
    ],
    [
      `bash -c "curl -H 'X-Api-Key: hunter2' x.dev"`,
      `bash -c "curl -H 'X-Api-Key: •••' x.dev"`,
    ],
    ["curl -H 'Cookie: a=hunt; b=er2' x.dev", "curl -H 'Cookie: •••' x.dev"],
    [
      'http x.dev PRIVATE-TOKEN:hunter2 a=1',
      'http x.dev PRIVATE-TOKEN:••• a=1',
    ],
    [
      'got Authorization: Bearer hunter2 back',
      'got Authorization: Bearer ••• back',
    ],
    [
      'failed: Authorization: ApiKey hunter2',
      'failed: Authorization: ApiKey •••',
    ],
    ['curl -u me\\:hunter2 x.dev', 'curl -u me\\:••• x.dev'],
    ['set C:\\token=hunter2 x', 'set C:\\token=••• x'],
    // Words around a command
    ["Couldn't run API_KEY='hunt er2' make", "Couldn't run API_KEY=••• make"],
    [
      "# the devs' box\nAPI_KEY='hunt er2' make",
      "# the devs' box\nAPI_KEY=••• make",
    ],
    ["# 5' tall\nmysql -p'hunt er2'", "# 5' tall\nmysql -p•••"],
  ])('leaves out the value: %s', (text, shown) => {
    expect(withoutSecrets(text)).toBe(shown)
  })

  it.each([
    'npm run build -- --max_tokens=4096',
    'deploy --no-token x',
    'deploy --token --dry-run',
    'docker login --password-stdin r.io',
    'list --page-token abc next_page_token=abc',
    'docker run -p 80:80 -u 1000:1000 app',
    'docker run --name mysql -p3306:3306 mysql',
    'mysql -uroot -p shop',
    'mysql -e x; mkdir -pfoo',
    'curl x.dev && docker run -u 1000:1000 app',
    'curl --user-agent=a:b x.dev',
    'ssh -p 22 login.x.dev',
    'grep -r "password" src',
    'iii trigger x-api-key::list',
    'git clone ssh://git@github.com/a/b',
    `open ${HTTP}://localhost:3000/a@b`,
    'make TOKEN=',
    'SKIP_AUTH=true code-server --auth none',
    'echo "use --token" now',
    "curl -d 'x -u' a:b",
    'docker login $(reg); mkdir -p a',
    'ffmpeg -pass 1 -i a.mp4',
    'waiting for http://localhost:3000…',
    'opening https://docs.example.com…',
    'opening https://localhost… (in the background)',
    // A variable or a command in place of the value says nothing secret
    'TOKEN=$TOKEN make',
    'API_KEY=$(op read x) make',
    'API_KEY=`op read x` make',
    'x=`mysql -p$PASS a`',
    'curl -H "Authorization: Bearer $TOKEN" x.dev',
    'curl -u "me:$PASS" x.dev',
    // … so a literal value with a `$` in it shows
    "TOKEN='pa$s' make",
  ])('keeps the rest as it is: %s', (text) => {
    expect(withoutSecrets(text)).toBe(text)
  })

  it.each([
    ["API_KEY='hunt er2…", 'API_KEY=•••'],
    ["curl -u 'me:hunter2…", "curl -u 'me:•••"],
    // … where the key may be the name
    ['curl -u hunter2hunter2hunt…', 'curl -u •••'],
    ['curl -u hunter2hunter2:x-oaut…', 'curl -u •••:x-oaut…'],
    [
      'curl -H "Authorization: Bearer hunter2…',
      'curl -H "Authorization: Bearer •••',
    ],
    ['git clone https://me:hunter2…', 'git clone https://me:•••…'],
    [
      'pg_dump postgres://me:hunter2… (in the background)',
      'pg_dump postgres://me:•••… (in the background)',
    ],
    [
      'git clone https://github_pat_11hunter2hunter2…',
      'git clone https://•••…',
    ],
    [
      'git clone https://ghp_hunter2hunter2:x-oauth-b…',
      'git clone https://•••:•••…',
    ],
  ])('leaves out a value whose end was cut off: %s', (text, shown) => {
    expect(withoutSecrets(text)).toBe(shown)
  })

  it('ends a very long text, and shows nothing of a value at the cut', () => {
    const shown = withoutSecrets(`${'a '.repeat(1998)}TOKEN=hunter2 make`)
    expect(shown.endsWith('a a TOKE…')).toBe(true)
    expect(
      withoutSecrets(`${'a'.repeat(3990)} TOKEN=hunter2 make`),
    ).not.toContain('hun')
  })

  it.each([
    'curl "',
    "curl '",
    'curl -u ',
    'curl -u a:"b;" \\\n',
    'curl $(',
    '`',
    '\\`',
    'sshpass -P -p ',
    "sshpass -P 'a' -p",
    "curl '-u' ",
    " '-token",
    'https://a:',
    '://-token:',
    'sshpass \\-a',
    'mysql -p',
    "TOKEN='",
    'token',
    '--token-',
    '://a:',
    'cookie: ',
    'a',
    ' ',
  ])('reads a long repetitive text in no time: %j', (part) => {
    const from = performance.now()
    withoutSecrets(part.repeat(4000))
    expect(performance.now() - from).toBeLessThan(1000)
  })
})
