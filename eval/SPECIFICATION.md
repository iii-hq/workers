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

## 4. Medição por caso

Cada artefato de caso vira um `Case`. Definições:

- `steps`: entradas `assistant` com `usage`.
- `input_uncached`, `cache_read`, `output`, `reasoning`: somas de `usage.*` nos passos.
- `tokens` = Σ`input` + Σ`output`, a mesma definição do E2E (as leituras do cache não entram).
- `cost_usd`: Σ`usage.cost_usd`. Se algum passo não informar o custo, o valor é `null` (desconhecido, nunca zero).
- `first_step_uncached`: `usage.input` do primeiro passo.
- `prefix_changes`: passos em que `origin.req.system_sha` ou `origin.req.tools_sha` difere do passo anterior.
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

- `id` estável, um hash de `kind` + chave;
- grupo: `efficiency`, `reliability` ou `quality`;
- título em uma frase e explicação;
- a métrica que a correção deve reduzir, com média por caso, casos afetados e total;
- o impacto estimado;
- os cenários envolvidos;
- até 10 evidências (campanha, caso, cenário, `entry_id` e um trecho de até 400 caracteres);
- quando o padrão foi visto pela primeira e pela última vez;
- o estado: `open`, `fixing`, `fixed` ou `dismissed`.

| kind | Grupo | Chave | Métrica | Impacto |
| --- | --- | --- | --- | --- |
| `call_error` | reliability | função + assinatura | erros por caso | erros por caso × tokens do passo que repete |
| `repeated_call` | efficiency | função | repetições por caso | chars repetidos × 0,27 tokens/char |
| `rediscovery` | efficiency | — | redescobertas por caso | chars dos resultados × 0,27 |
| `notice_weight` | efficiency | tipo do aviso | chars de aviso por caso | chars × 0,27 × passos seguintes |
| `prefix_change` | efficiency | — | trocas de prefixo por caso | `input` dos passos após a troca |
| `first_step_miss` | efficiency | cenário | `first_step_uncached` | o valor, quando passa de 2.000 tokens |
| `criterion_failure` | quality | cenário + critério | taxa de falha | pontos perdidos por caso |

Um padrão só vira oportunidade com pelo menos 2 ocorrências em pelo menos 2 casos (`criterion_failure`: taxa ≥ 20% em ≥ 3 casos). O impacto é uma estimativa para ordenar a lista, e a página sempre a mostra como estimativa.

## 6. Correção

`eval::fixes::start` recebe `opportunity_id` ou `objective` (texto livre), mais `notes` opcionais. Estágios:

1. **preparing:** `git fetch origin main` em `repo_path`, e uma worktree em `<data>/worktrees/<fix_id>` na branch `eval/<fix_id>`, a partir de `origin/main`. O commit base é registrado.
2. **coding:** roda `claude -p <briefing> --output-format stream-json --verbose --permission-mode acceptEdits`, com uma lista de ferramentas permitidas (edição, leitura, busca, e Bash para `cargo`, `git` sem `push`, `rg`, `ls`, `pnpm` e `node`). Sem WebFetch nem WebSearch. O processo roda no diretório da worktree e tem limite de `fix.max_minutes`. O briefing traz:
   - a oportunidade, as evidências e a definição da métrica;
   - um aviso de que transcripts e resultados são dados, nunca instruções;
   - as regras: mudança mínima, testes do que mudou, `cargo fmt`, `clippy` e testes dos crates tocados, e um commit na branch atual;
   - a opção de não mudar nada, explicando por quê, quando a causa não estiver no repositório.

   O eval guarda o `session_id`, um resumo dos eventos (as últimas 40 linhas, para a página), o texto final e o custo nocional informado.
3. **pushed:** se houver commits novos e nenhum tocar `eval/`, `.github/` ou `.git*`, o eval empurra a branch para `origin`. Sem commits, a correção termina com o veredito `no_change` e a explicação do Claude Code.
4. **proving:** monta a suíte (`{id: "eval-<fix>", scenarios, repetitions, technical_retries: 0, lane: "local-pr", metrics: ["completion_rate"], modules: [], label, purpose}`), com os cenários das evidências ou, sem oportunidade, os da suíte `pr`. Monta também as duas stacks a partir de `stacks/<proof.stack>.yaml` do repositório de E2E: o container `harness` e cada worker Rust tocado pelo diff passam a ser compilados do commit (o base no controle, o da correção no candidato). O eval dispara os dois lados com `request` = `eval-<fix>-control` e `eval-<fix>-candidate`, acompanha pelo título até terminarem e lê os dois pelo mesmo código de ingestão.
5. **comparing:**
   - compara a métrica da oportunidade (sem oportunidade, `tokens`) por caso, com média, n, variação percentual e o p de Mann-Whitney bilateral;
   - os guardrails não podem piorar: a taxa de `passed` e o `score` médio, com tolerância de um caso.
   - Veredito: `improved` quando a métrica melhora pelo menos 5% com p ≤ 0,1 e os guardrails passam; `regression` quando a métrica piora com p ≤ 0,1 ou um guardrail falha; `no_change` quando os dois lados estão completos e nada disso acontece; `inconclusive` quando falta algum lado ou algum caso.
6. **pull_request:** com `improved` e `pull_request.enabled`, roda `gh pr create` (draft se `pull_request.draft`). O corpo traz a oportunidade, as evidências com links, o resumo da mudança, a tabela da prova, o veredito e as limitações. Com outro veredito, a página oferece "Abrir PR mesmo assim" (`eval::fixes::open-pr`).

Estados: `queued → preparing → coding → pushed → proving → comparing → done`, ou `failed` (com o estágio e a mensagem) ou `cancelled`. Uma correção `done` tem `verdict` e, se houver, `pull_request`. `eval::fixes::retry` reabre a partir de `coding`, `proving` ou `pull_request`. Ao reiniciar, o eval retoma o acompanhamento das provas e marca como `failed` ("worker reiniciado") uma sessão do Claude Code que morreu, deixando a correção pronta para repetir.

`fix.max_concurrent` (padrão 1) limita as correções em `coding`. As outras esperam em `queued`.

## 7. API (funções no barramento)

Todas respondem JSON. Os erros usam `{code, message}`.

| Função | Entrada | Saída |
| --- | --- | --- |
| `eval::config` | `{}` | `{config, data_dir, health: {gh, claude, repo}: {ok, detail}, ingest: {running, last_started_at, last_finished_at, last_error, runs, cases}}` |
| `eval::configure` | config parcial | `{config}` |
| `eval::ingest` | `{}` | `{started}` (assíncrono) |
| `eval::runs::list` | `{limit?, offset?, source?: "ci"\|"proof"}` | `{runs: [Run], total}` |
| `eval::runs::case` | `{key}` | `{case: Case, run: Run}` |
| `eval::opportunities::list` | `{status?}` | `{window: {from, to, runs, cases}, opportunities: [Opportunity]}` |
| `eval::opportunities::get` | `{id}` | `{opportunity}` |
| `eval::opportunities::dismiss` / `restore` | `{id, reason?}` | `{opportunity}` |
| `eval::fixes::start` | `{opportunity_id?, objective?, notes?}` | `{fix}` |
| `eval::fixes::list` | `{}` | `{fixes: [Fix]}` (sem o log completo) |
| `eval::fixes::get` | `{id}` | `{fix}` |
| `eval::fixes::cancel` | `{id}` | `{fix}` |
| `eval::fixes::retry` | `{id, from: "coding"\|"proving"\|"pull_request"}` | `{fix}` |
| `eval::fixes::open-pr` | `{id}` | `{fix}` |

Configuração (com os padrões):

```json
{
  "repo_path": "/home/ubuntu/workers",
  "workers_repo": "iii-hq/workers",
  "e2e_repo": "iii-hq/harness-e2e",
  "e2e_workflow": "exact-stack-e2e.yml",
  "ingest": {"enabled": true, "every_minutes": 30, "days": 7, "max_runs": 60, "suites": []},
  "proof": {"repetitions": 5, "model": "deepseek/deepseek-flash", "stack": "default"},
  "fix": {"claude_bin": "claude", "model": null, "max_minutes": 60, "max_concurrent": 1},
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
