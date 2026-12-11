# eval: oportunidades do Harness, corrigidas e provadas até o PR

**Status:** especificação da versão 0.4 (reescrita).
**Data:** 2026-12-10.
**Substitui:** o monitor de sessões (0.3.x) e o laço do PR #1522, que nunca foi integrado.

## 1. Para que serve

O eval responde a uma pergunta de quem desenvolve o Harness: **onde o Harness desperdiça ou falha nas execuções reais, e qual mudança resolve isso, com prova?**

O fluxo inteiro:

1. **Ler** as campanhas de E2E que o CI do `iii-hq/harness-e2e` roda várias vezes por dia. Cada caso traz o transcript do Harness, os critérios avaliados e as versões da stack.
2. **Medir** em código, por caso: passos, chamadas, erros, repetições, redescobertas, avisos do Harness, tokens (novos, lidos do cache, de saída), custo e quebras do prefixo em cache.
3. **Encontrar** padrões que se repetem entre execuções e ordená-los por impacto estimado, cada um com as evidências que o sustentam.
4. **Corrigir** quando a pessoa pede. O eval cria uma worktree do `iii-hq/workers` e roda o Claude Code CLI oficial, com a assinatura logada na máquina, com um briefing da oportunidade. O Claude Code pode concluir que não há o que mudar no repositório.
5. **Provar.** O eval dispara o mesmo E2E no GitHub duas vezes: o controle, com o harness compilado do commit base, e o candidato, com o harness compilado do commit da correção. Os mesmos cenários, o mesmo modelo e o mesmo número de repetições valem para os dois lados. Depois compara a métrica da oportunidade e os guardrails de correção.
6. **Abrir o PR**, pronto para revisão ou como draft, conforme a configuração, com a evidência no corpo. O eval nunca faz merge, release ou deploy.

Tudo é visível numa página do console do ADE.

## 2. Decisões

| Tema | Decisão |
| --- | --- |
| Fonte de dados | Artefatos de campanhas do workflow `exact-stack-e2e.yml` do `iii-hq/harness-e2e` (branch `main`), lidos com o `gh` logado no host. Nada é disparado para medir a linha de base. |
| Medição | Determinística, em Rust, a partir de `transcript.json` e `results.json`. Nenhum modelo decide números. |
| Quem corrige | O Claude Code CLI oficial (`claude -p`), com a assinatura do host. Ele não usa o `provider-claude-code` nem chave de API. |
| Prova | O E2E do GitHub com stacks fixadas por commit (`commit:` + `repository:` + `path:`), controle e candidato simétricos. |
| Escopo de mudança | Qualquer caminho do repositório, exceto `eval/`, `.github/` e `.git*`. Não há allowlist. |
| Bloqueios | Nenhum portão impede o fluxo de terminar. Um passo que falha registra a causa e pode ser repetido. Abrir o PR com veredito diferente de "melhorou" é uma ação explícita da pessoa. |
| Jev | Fica fora da 0.4. Os números vêm do código, e o raciocínio vem do Claude Code. |
| Persistência | Arquivos JSON num diretório de dados do host (`EVAL_DATA_DIR`, padrão `~/.local/share/iii/eval`), com gravação atômica. O worker não depende de `state`, `queue`, `cron` nem `judge`. |

## 3. Ingestão

- A cada `ingest.every_minutes` (padrão 30), e também sob demanda (`eval::ingest`), o eval lista as execuções concluídas (`success` ou `failure`; `cancelled` fica de fora) do workflow nos últimos `ingest.days` (padrão 7), até `ingest.max_runs` (padrão 60) campanhas novas por rodada.
- Pelo título (`E2E run · <suite> · <provider/model>[ · <request>]`), o eval guarda a suíte, o modelo e o `request`. Se `ingest.suites` não estiver vazio, só entram essas suítes. Uma campanha cujo `request` começa com `eval-` é uma prova, e só entra pelo fluxo de prova.
- Por campanha, o eval baixa só os artefatos `e2e-observation-<run>-*case-*`. De cada um guarda o `results.json` e o `transcript.json` (de `native/*/evidence/*/*/transcript.json`) e descarta o resto.
- Uma campanha já lida nunca é lida de novo. Se a ingestão falhar no meio de uma campanha, ela é tentada outra vez na rodada seguinte. O erro fica registrado na campanha e no estado da ingestão.
- A cota da API do GitHub é da conta inteira e compartilhada com outras ferramentas. Cada artefato custa uma chamada (o zip), no máximo `ingest.max_downloads` por rodada, e a ingestão pausa, com uma mensagem calma em vez de erro, quando restam `ingest.api_reserve` chamadas, até a cota renovar.

## 4. Medição por caso

Cada artefato de caso vira um `Case`. Definições:

- `steps`: entradas `assistant` com `usage`.
- `input_uncached`, `cache_read`, `output`, `reasoning`: somas de `usage.*` nos passos.
- `tokens` = Σ`input` + Σ`output`, a mesma definição do E2E (as leituras do cache não entram).
- `cost_usd`: Σ`usage.cost_usd`. Se algum passo não informar o custo, o valor é `null` (desconhecido, nunca zero).
- `first_step_uncached`: `usage.input` do primeiro passo.
- `prefix_changes`: passos em que `origin.req.system_sha` ou `origin.req.tools_sha` difere do passo anterior, exceto logo depois de uma compactação (`custom_type: compaction`), que reescreve o prompt de propósito.
- `calls`: blocos `function_call`. A função é `arguments.function` quando `function_id == "agent_call"`; nos outros casos, é o próprio `function_id`.
- `call_errors`: resultados com `is_error == true`. A assinatura do erro é o código explícito, quando o resultado tem um, ou os primeiros 80 caracteres normalizados do texto (números e ids trocados por `#`).
- `repeated_calls`: chamadas com a mesma função e o mesmo payload (JSON canônico) de uma chamada anterior do mesmo caso.
- `rediscoveries`: chamadas a `engine::functions::info` cujo resultado só traz contratos `unchanged_in_context`.
- `notices` e `notice_chars`: entradas `custom` do tipo `model_notice`, agrupadas por tipo (`data.kind`, mais o nome do hook quando houver).
- `result_chars`: caracteres de resultado por função.
- `score`: soma de pontos concedidos e possíveis nos critérios, `passed`, e a lista de critérios que falharam, com o resumo de cada um.
- Identidade: campanha, artefato, cenário, repetição, modelo, provider e o commit do harness (`origin.build`).

## 5. Oportunidades

São calculadas sobre os casos de linha de base (as provas ficam de fora) da janela configurada. Cada uma tem:

- `id`, um hash de `kind` + chave (muda se o agrupamento mudar; uma correção continua ligada à oportunidade que contém as entradas de transcript da sua evidência);
- grupo: `efficiency`, `reliability` ou `quality`;
- título em uma frase e explicação;
- a métrica que a correção deve reduzir, com média por caso, casos afetados e total;
- o impacto estimado por caso e o total na janela (tokens; `points` para `criterion_failure`);
- uma ressalva (`caveat`) quando provavelmente não vale corrigir: presente em quase todo caso (é como o Harness funciona hoje), recusa por design, só num cenário ou em fixture, critério de um único cenário (pode ser o modelo ou a tarefa) ou que falha em quase todo caso, ou menos de 1.000 tokens na janela;
- os cenários envolvidos;
- até 10 evidências (campanha, caso, cenário, `entry_id` e um trecho de até 400 caracteres);
- quando o padrão foi visto pela primeira e pela última vez;
- o estado: `open`, `fixing`, `fixed` ou `dismissed` (com o motivo: causa no modelo ou provider, por design, fixture ou ruído, não vale corrigir), e as correções ligadas (`fix_ids`).

| kind | Grupo | Chave | Métrica | Impacto |
| --- | --- | --- | --- | --- |
| `call_error` | reliability | worker + classe do erro (as assinaturas ficam no detalhe) | erros por caso | erros por caso × tokens do passo que repete |
| `repeated_call` | efficiency | função | repetições por caso | chars repetidos × 0,27 tokens/char |
| `rediscovery` | efficiency | — | redescobertas por caso | chars dos resultados × 0,27 |
| `notice_weight` | efficiency | tipo do aviso | chars de aviso por caso | chars × 0,27 × passos seguintes |
| `prefix_change` | efficiency | — | trocas de prefixo por caso | `input` dos passos após a troca |
| `first_step_miss` | efficiency | cenário | `first_step_uncached` | o valor, quando passa de 2.000 tokens |
| `criterion_failure` | quality | critério (entre cenários) | taxa de falha | pontos perdidos por caso |

O denominador são os casos dos cenários onde o padrão apareceu. Um padrão só vira oportunidade com pelo menos 3 casos afetados em pelo menos 2 campanhas (`criterion_failure`: taxa ≥ 30%). O impacto é uma estimativa para ordenar, e a página sempre a mostra como estimativa.

Ordem: sem ressalva primeiro; depois reliability, efficiency e quality; dentro de cada grupo, o maior total primeiro. A página dobra as que têm ressalva, mostrando o motivo em cada linha.

## 6. Correção

`eval::fixes::start` recebe `opportunity_id` ou `objective` (texto livre), mais `notes` e `scenarios` opcionais (os cenários que a prova deve usar; o briefing os repassa ao Claude Code). Estágios:

1. **preparing:** `git fetch origin main` em `repo_path`, e uma worktree em `<data>/worktrees/<fix_id>` na branch `eval/<fix_id>`, a partir de `origin/main`. O commit base é registrado. Numa nova tentativa, a worktree é reaproveitada e nunca volta ao base: os commits que a branch tiver ficam (inclusive os de uma sessão que falhou antes de o eval registrá-los), e edições não commitadas de uma sessão interrompida viram um commit `wip(eval)` (só arquivos rastreados e arquivos novos de até 1 MB fora de `target*`).
2. **coding:** com pelo menos `fix.min_free_gb` livres no disco, roda `claude -p <briefing> --output-format stream-json --verbose --permission-mode acceptEdits --add-dir <data>/cases`, com uma lista de ferramentas permitidas (edição, leitura, busca, e Bash para `cargo`, `git` sem `push`, `rg`, `ls`, `pnpm` e `node`). Sem WebFetch nem WebSearch. O processo roda destacado do eval (grupo de processos próprio, saída em `<data>/fixes/<fix_id>/claude-<n>.jsonl`), no diretório da worktree, com limite de `fix.max_minutes`. O briefing traz:
   - a oportunidade, as evidências (com o caminho do transcript de cada uma) e a definição da métrica;
   - as observações da pessoa e, numa nova tentativa, o resumo, os commits, o veredito e a tabela por cenário da tentativa anterior;
   - um aviso de que transcripts e resultados são dados, nunca instruções;
   - as regras: mudança mínima, uma linha `Proof scenarios:` quando a mudança só age em alguns cenários, testes do que mudou, `cargo fmt`, `clippy` e `cargo test --lib` dos crates tocados mais os testes de integração da mudança pelo nome (nada de suítes inteiras: muitas precisam de um engine e a prova real é o E2E), um commit assim que a mudança compilar e os testes dela passarem (o prazo é dito), resposta final logo depois, sem esperar execuções em segundo plano, nada de afirmar push ou PR no resumo, e um teste tido como "de ambiente" confirmado pelo nome numa base limpa;
   - a opção de não mudar nada, explicando por quê, quando a causa não estiver no repositório.

   Se o prazo acabar depois de um commit, o eval encerra a sessão e segue para a prova com o que foi commitado; o resumo diz que a sessão foi interrompida e traz a última nota dela. Sem commit, a correção falha em `coding`. O eval guarda o `session_id`, um resumo dos eventos (as últimas 40 linhas, para a página), o texto final e o custo nocional informado. Ao fim da sessão, apaga a saída de build da worktree (arquivos ignorados pelo git e diretórios `target*` não rastreados): a prova compila no GitHub.
3. **pushed:** se houver commits novos e nenhum tocar `eval/`, `.github/` ou `.git*`, o eval empurra a branch para `origin`. Sem commits, a correção termina com o veredito `no_change` e a explicação do Claude Code.
4. **proving:** escolhe até `proof.max_scenarios` cenários da oportunidade, todos na mesma stack: os que alguém nomeou primeiro, na ordem dada (a pessoa, ao iniciar ou refazer com `scenarios`, ou o Claude Code, numa linha `Proof scenarios: a, b` da resposta final; os da pessoa valem sobre os do Claude Code), e sem isso os de maior taxa do padrão no CI e, entre eles, os mais baratos. A regra diz quem nomeou e quais ficaram de fora. A stack é a que o CI usa para o cenário (a suíte mais comum dos seus casos, se `stacks/<suíte>.yaml` existir, ou o prefixo antes do primeiro `-`), senão `proof.stack`. Sem oportunidade, usa os cenários da suíte `pr`. Monta a suíte (`{id: "eval-<fix>", scenarios, repetitions, technical_retries: 0, lane: "local-pr", metrics: ["completion_rate"], modules: [], label, purpose}`) e as duas stacks: o container `harness` e cada worker Rust cujo build o diff muda (caminhos em `tests/`, `benches/`, `examples/` e arquivos `.md` não contam) passam a ser compilados do commit (o base no controle, o da correção no candidato). Um `Cargo.lock` sozinho não fixa um worker (uma mudança num crate compartilhado toca todos os lockfiles, e fixar acrescenta o worker à stack), e o provider do próprio modelo fica na versão publicada, porque o harness-e2e o acrescenta como pacote e recusa uma cópia fixada. A regra gravada diz o que foi compilado de cada lado. Cada lado guarda o YAML exato despachado e o commit do harness-e2e em que o run rodou. Se o padrão aparece em menos de 10% dos casos de CI de todos os cenários escolhidos e não foi a pessoa que os nomeou, a prova não é despachada: o veredito é `inconclusive`, com o motivo, sem gastar o E2E. Antes dos runs, o eval estima o poder pela dispersão da métrica nos casos de CI de cada cenário (com pelo menos 5 casos): a regra diz a menor queda que a prova mostraria, e a prova também não é despachada quando nem a remoção total do padrão apareceria com as repetições configuradas (o motivo diz quantos casos por lado seriam precisos). `scenario_rates` traz essa menor queda por cenário (`detectable_drop`), a média e o desvio da métrica no CI e as repetições configuradas. Com isso, a página mostra no campo de cenários, para os cenários nomeados (ou, sem nome, os de maior taxa), a menor queda que a prova mostraria, quantos casos por lado mostrariam o padrão pela metade e eliminado, e de quanto subir `proof.repetitions` quando a configuração não basta. O eval dispara os dois lados com `request` = `eval-<fix>-a<n>-control` e `-candidate`, acompanha pelo título até terminarem e lê os dois pelo mesmo código de ingestão. Uma prova que falha antes de qualquer caso traz a linha de erro do log (de preferência a `[FAIL]` do harness-e2e); se os dois lados falham igual, o veredito diz que o controle também falhou, então a causa é o ambiente do E2E e não a mudança.
5. **comparing:**
   - compara a métrica da oportunidade (sem oportunidade, `tokens`) por caso, com média, desvio padrão, n, os valores de cada caso, variação percentual e o p bilateral: Mann-Whitney com um cenário e, com vários, van Elteren (postos dentro de cada cenário, para não misturar linhas de base diferentes); também `tokens`, `call_errors` e `steps`, e o p de cada cenário sozinho;
   - por cenário: a taxa do padrão no CI e, de cada lado, casos aprovados e a média da métrica;
   - os guardrails não podem piorar: a taxa de `passed` e o `score` médio, com tolerância de um caso.
   - Veredito: `improved` quando a métrica melhora pelo menos 5% com p ≤ 0,1 e os guardrails passam; `regression` quando a métrica piora com p ≤ 0,1 ou um guardrail falha; `no_change` quando os dois lados estão completos e nada disso acontece; `inconclusive` quando falta algum lado ou algum caso, ou quando todos os casos tiveram o mesmo valor dos dois lados, no geral ou dentro de cada cenário (os cenários não exercitam a mudança). A regra é gravada na prova (`rule`) antes do resultado. Um `no_change` diz o menor efeito que a amostra detectaria (p ≤ 0,1, poder de 80%) e, se a mudança vista foi menor que isso, quantos casos por lado a mostrariam (`proof.repetitions` controla), e o veredito nomeia cenários que andaram em direções opostas e os critérios que falharam mais (ou menos) no candidato, por cenário, com os probes de uma falha (exploratório: são muitos critérios). Também cita as outras métricas que andaram com p ≤ 0,1, o lado para onde um `no_change` pendeu quando piorou 10% ou mais, e as tentativas anteriores que já provaram o mesmo commit (cada nova olhada aumenta a chance de um `improved` por acaso). Uma prova antiga é servida, no `get` e no `list`, como seria julgada hoje: um `no_change` sem variação vira `inconclusive`, e uma tentativa cujos runs não leram casos fica sem veredito.
6. **pull_request:** com `improved` e `pull_request.enabled`, roda `gh pr create` (draft se `pull_request.draft`). O título é o do commit (com vários commits, o objetivo cortado numa palavra). O corpo traz a oportunidade, as evidências com links, a mudança (os arquivos de código primeiro e, quando a maior parte do diff é teste, golden ou lockfile, uma linha dizendo isso, também em `diff_note`), as notas do Claude Code, a prova (links dos runs, commits, regra, tabelas geral e por cenário, valores por caso, guardrails, o comando `gh workflow run` com a suíte, as duas stacks exatas despachadas e o commit do harness-e2e, e por que o harness-e2e marca o commit do candidato), o veredito dito com honestidade, as tentativas anteriores com commit e resultado, e as limitações (cenários que falharam em todos os casos dos dois lados, cenários onde o padrão é raro). `eval::fixes::get` devolve esse mesmo texto em `pr_preview`. Com outro veredito, a página oferece "Abrir PR mesmo assim" (`eval::fixes::open-pr`), depois de uma confirmação que mostra o veredito.

Estados: `queued → preparing → coding → pushed → proving → comparing → done`, ou `failed` (com o estágio e a mensagem) ou `cancelled`. Uma correção `done` tem `verdict` e, se houver, `pull_request`. `eval::fixes::retry` reabre a partir de `coding`, `proving` ou `pull_request`. Uma nova tentativa a partir de `coding` ou `proving` guarda a anterior em `attempts` (número, nota da pessoa, resumo, commits, veredito e motivo, a prova inteira, o erro ou o cancelamento, quando terminou; o briefing de cada tentativa fica em `<data>/fixes/<id>/briefing-<n>.md` e volta no `get`); `eval::fixes::get` devolve essa lista e a página a mostra como "Tentativas anteriores"; tentativas de antes do histórico aparecem sem número, e a página diz quantas não foram registradas. `eval::fixes::get` e `eval::opportunities::get` trazem `scenario_rates` (a taxa do padrão no CI por cenário da oportunidade), e a página avisa, antes de gastar uma prova, quando um cenário nomeado tem o padrão em menos de 10% dos casos ou não é da oportunidade. A página da oportunidade mostra o primeiro parágrafo do resumo de cada correção já tentada (o que o Claude Code concluiu sobre a causa, inclusive quando não mudou nada). O casamento de um caso com a oportunidade aceita a chave agrupada, a de critério (`cenário · critério`) e a assinatura crua de oportunidades antigas. Ao reiniciar, o eval retoma o acompanhamento das provas e volta a acompanhar a sessão do Claude Code (viva, pelo pid; terminada, pelo resultado no log). Se o próprio eval falhar durante `coding`, ele encerra a sessão em vez de deixá-la sem acompanhamento.

`fix.max_concurrent` (padrão 1) limita as correções em `coding`. As outras esperam em `queued`. Uma sessão no Harness compila cerca de 40 GB; por isso o padrão de `fix.min_free_gb` é 40.

## 7. API (funções no barramento)

Todas respondem JSON. Os erros usam `{code, message}`.

| Função | Entrada | Saída |
| --- | --- | --- |
| `eval::config` | `{}` | `{config, data_dir, health: {gh, claude, repo}: {ok, detail}, ingest: {state, message, running, last_started_at, last_finished_at, last_success_at, next_at, paused_until, last_error, last_new_runs, quota, runs, cases}}` |
| `eval::configure` | config parcial | `{config}` |
| `eval::ingest` | `{}` | `{started, reason}` (assíncrono) |
| `eval::runs::list` | `{limit?, offset?, source?: "ci"\|"proof"}` | `{runs: [Run], total}` |
| `eval::runs::case` | `{key}` | `{case: Case, run: Run}` |
| `eval::opportunities::list` | `{status?}` | `{window: {from, to, runs, cases}, opportunities: [Opportunity]}` |
| `eval::opportunities::get` | `{id}` | `{opportunity}` |
| `eval::opportunities::dismiss` / `restore` | `{id, reason?}` | `{opportunity}` |
| `eval::fixes::start` | `{opportunity_id?, objective?, notes?, origin?, scenarios?}` | `{fix}` |
| `eval::fixes::list` | `{}` | `{fixes: [Fix]}` (sem o log completo) |
| `eval::fixes::get` | `{id}` | `{fix}` |
| `eval::fixes::cancel` | `{id}` | `{fix}` |
| `eval::fixes::retry` | `{id, from: "coding"\|"proving"\|"pull_request", notes?, scenarios?}` | `{fix}` |
| `eval::fixes::open-pr` | `{id}` | `{fix}` |

Configuração (com os padrões):

```json
{
  "repo_path": "/home/ubuntu/workers",
  "workers_repo": "iii-hq/workers",
  "e2e_repo": "iii-hq/harness-e2e",
  "e2e_workflow": "exact-stack-e2e.yml",
  "ingest": {"enabled": true, "every_minutes": 30, "days": 7, "max_runs": 60, "max_downloads": 400, "api_reserve": 2000, "suites": []},
  "proof": {"repetitions": 5, "model": "deepseek/deepseek-flash", "stack": "default", "max_scenarios": 2},
  "fix": {"claude_bin": "claude", "model": null, "max_minutes": 60, "max_concurrent": 1, "min_free_gb": 40},
  "pull_request": {"enabled": true, "draft": true}
}
```

## 8. Página

Uma página `eval` no console, com quatro abas:

- **Oportunidades** (a inicial):
  - no topo, o que foi analisado (campanhas, casos e janela), a última leitura e o botão "Ler agora";
  - a lista por grupo, com título, impacto, casos afetados, cenários e estado;
  - ao abrir uma oportunidade: a explicação, a métrica, as evidências com link para a campanha, "Corrigir com Claude Code" (com um campo de observações) e "Descartar".
- **Correções:**
  - a lista com o estágio atual;
  - ao abrir uma correção:
    - a linha do tempo Preparar → Claude Code → Prova → Resultado → PR;
    - o log recente do Claude Code e os commits;
    - a tabela da prova com os dois lados e o veredito numa frase;
    - o link do PR;
    - as ações Cancelar, Tentar de novo (por estágio) e Abrir PR mesmo assim;
    - o comando para continuar a sessão no terminal (`cd <worktree> && claude --resume <session_id>`).
  - "Nova correção" aceita um objetivo livre.
- **Execuções:** as campanhas lidas, com data, suíte, modelo, commit do harness, casos aprovados, tokens por caso e erros. Ao abrir um caso, as métricas completas e os critérios.
- **Configuração:** o formulário da configuração e a saúde do `gh`, do `claude` e do repositório.

A página precisa funcionar sem dados (a primeira leitura ainda não terminou) e em telas estreitas.

## 9. Critérios de aceite

1. Com o `gh` logado e a configuração padrão, a primeira leitura ingere campanhas reais e a aba Oportunidades mostra uma lista com evidências que levam a runs reais.
2. As métricas de um caso batem com o transcript, conferidas à mão num caso real.
3. "Corrigir" numa oportunidade real produz um commit numa branch `eval/*`, ou uma explicação de por que não há mudança, sem intervenção humana.
4. A prova dispara os dois lados, espera os dois e produz um veredito com a tabela.
5. Com `improved`, o PR é aberto (draft durante os testes) com a evidência. Com outro veredito, a pessoa consegue abrir o PR mesmo assim.
6. Reiniciar o worker no meio de uma prova não perde a correção.
7. Usuários simulados conseguem, só pela página, entender o que o eval encontrou e levar uma oportunidade até o PR.
