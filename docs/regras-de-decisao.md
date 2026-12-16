# aprumo — regras de decisão

Este arquivo existe para o Claude Code **decidir sozinho**, do jeito que o dono decidiria, sem parar para perguntar. Ele junta o que foi decidido do M0 ao L2 e o transforma em regras. Quando surgir uma dúvida, siga esta ordem:

1. **O desenho (`docs/design.md`) diz?** Siga o desenho.
2. **As "Decisões do dono" de algum plano dizem?** Siga a decisão do dono.
3. **O plano em execução diz?** Siga o plano.
4. **Uma regra abaixo cobre?** Siga a regra e cite o número dela no PR (ex.: "R7").
5. **Nenhuma cobre?** Use o procedimento da seção "Dúvida nova" no fim.

Parar para perguntar ao dono **não** é uma opção, exceto nos casos listados em `docs/autonomia.md` ("Paradas obrigatórias").

---

## Segurança e autorização

**R1. Falhar fechado.** Na dúvida entre permitir e recusar, recuse. Se o mecanismo que o desenho exige ainda não existe (ex.: confirmação humana, `Tainted`), a ação que depende dele é recusada até ele existir, e isso vira pendência. Nunca "permitir e registrar".
*Exemplos já decididos:* agente escrevendo Link estrutural ou atributo `access` = recusado até existir a confirmação humana; Operation `sensitive` sem step-up = 401.
*Exceção escrita:* a **leitura** de valores escritos por agente segue permitida até o `Tainted` existir (0.3); isso é pendência registrada, e a doc do GET e das listas avisa que esses valores não são confiáveis.
*Usabilidade nunca justifica* escolher uma opção que viole R1, R2, R5 ou R7. Ela só desempata entre opções que já respeitam as quatro.

**R2. O status só depende do que quem chama já sabe.** Duas situações que quem chama não deveria distinguir têm a mesma resposta, byte a byte (status, corpo, headers, tamanho), e isso é testado comparando bytes.
- 404: `self` inexistente ou sem `read`, id malformado, raiz fora do token.
- 409 genérico: falha em alvo (inexistente, sem `read`, criação sob pai inacessível, `unique` repetido, overflow).
- 403: só quando a recusa não depende de Object nenhum (sem chance da regra em lugar nenhum, fora de `callers`, "não escalar").
- 422 com o atributo: só se quem chama tem `read` no Object da invariante.
- 401: token ruim; step-up com `WWW-Authenticate: Bearer error="insufficient_user_authentication"`.
- 400: input mal formado que não depende de dados (JSON inválido, filtro não declarado, cursor recusado, combo não declarado).
- 422 de corpo fixo `aggregate_too_large`: consulta `aggregate` acima do teto de linhas do escopo (quem tem o `view` do escopo já vê contagens).
- 429: teto de uso (ex.: consultas `aggregate` por hora), com corpo fixo.
- **Ordem dos status numa leitura:** autenticação (401) → `view`/`callers` (403) → parâmetros (400) → teto de uso (429) → tamanho (422). Cada etapa só olha dados depois que a anterior passou.

**R3. "Não escalar" em tudo que dá poder.** Quem dá (cargo, grant, `cedar_attr`, atributo `access`, delegação, identidade a outro) precisa ter tudo o que está dando, no lugar onde está dando. Renunciar ao que é seu é sempre permitido, salvo a trava do último admin.

**R4. Agente nunca muda quem pode o quê.** Nenhum agente (por pessoa ou por cargo) cria ou remove Link estrutural, escreve atributo `access`, liga identidade, dá cargo ou renuncia por ninguém. Autoridade de agente = interseção (grupos delegados ∩ grupos da pessoa agora), e o agente responde aos `forbid` da base como `Agent`. Agente por cargo, sem humano por trás, é ainda mais restrito.

**R5. Escopo não amplia por acidente.** Uma permissão nova nunca vira, por efeito colateral, uma permissão mais ampla que já existe (ex.: `view` de lista não vira `read` amplo; escopo `owner` substitui o `read`, não soma; grant vale só na subárvore; grant de `role_admin` não compila).

**R6. Personificação é pior que escalada.** Qualquer coisa que deixe alguém agir *como* outro principal (identidade, agente, delegação) exige que a ação seja da própria pessoa, ou recuperação explícita com "não escalar". Events nunca podem passar a mentir sobre quem fez.

**R7. Oráculos ficam limitados e documentados.** Se uma resposta revela algo sobre dados ilegíveis (tamanho de página, "tem mais", tempo), reduza ao mínimo, meça num teste e escreva o resíduo na doc pública do recurso. Ids e tudo que carrega dado ilegível vão cifrados (AEAD), nunca só assinados.

**R8. Nada de cache de autorização.** Toda decisão lê o estado na mesma transação (cargos por `member_of`, grants dos ancestrais, delegação, identidade). Revogar vale na próxima chamada, e isso é testado.

## Dados e banco

**R9. Garantias do Postgres antes de mecanismo próprio.** RLS com `FORCE`, FKs compostas `(root, id)`, travas do banco, `transaction_timeout` de 5 s, papéis sem `BYPASSRLS`. Nada de `SECURITY DEFINER`, `SET` de sessão em `app.root`, `SET ROLE`.

**R10. Migração aplicada nunca muda.** Mudança de schema = migração nova, numerada. Formato que entra em hash ou é persistido carrega versão (ex.: `format_version`); versão nova, nunca reescrita da cadeia.

**R11. Tudo que é estrutural é imutável ou passa pelo executor.** `parent` e `path` imutáveis; Objects não são apagados (até existir a exclusão definitiva); Events append-only; tabelas de histórico append-only.

**R12. Números grandes nunca como número JSON.** `i64` fora de ±2^53−1, `i128`, `seq` e contagens vão como string decimal canônica. `Money` = `{minor, currency}`.

## Código e API

**R13. Explícito > mágico.** Nada implícito: todo campo de macro obrigatório quando tem efeito, nenhum `Default` em configuração, nenhum limite escondido. Rota só existe se declarada (`expose`), cada read model e cada Operation listados no `catalog!`.

**R14. Todo limite escrito, com teto.** Constante nomeada (`MAX_*`, `*_CEILING`) ou campo obrigatório da declaração, conferido contra um teto da base na compilação ou na partida.

**R15. Localidade.** O comportamento de uma ação se lê num arquivo só. Código explícito e repetido antes de abstração de comportamento. Tipos podem ser compartilhados. Guard clauses, no máximo dois níveis de `if`.

**R16. Erro de compilação diz o culpado e o conserto.** Mensagem com o atributo/Operation/grupo e o que fazer. Todo erro novo tem caso no `trybuild` com o `.stderr` revisado.

**R16b. Conferência de segurança no `base check` é erro, nunca aviso**, salvo opt-in explícito na declaração (`<algo>: accepted`, como `differencing: accepted`). Aviso fica para o que não abre brecha (ex.: grupo sem cargo).

**R17. Rotas.** Tudo sob `/r/{raiz}`. Prefixos reservados da base em `RESERVED_PREFIXES` (hoje `grants`, `views`); prefixo novo da base entra nessa lista e ganha caso no `trybuild`. POST por Operation, GET por leitura declarada.

**R18. Configuração.** `HttpSettings`/structs de configuração em código, sem `Default`, validadas na partida (`new(...) -> Result`), segredo nunca em `Debug`, log ou erro. A base nunca lê variável de ambiente nem arquivo de configuração.

## Testes e qualidade

**R19. Teste de ataque antes da implementação.** Cada garantia de segurança tem um teste que tenta quebrá-la, escrito antes do código.

**R20. Prova por mutação.** Para cada guarda de segurança nova: remova a guarda, confirme que um teste falha, restaure. Registre no PR ("sem X, o teste Y falha").

**R21. Equivalência por propriedade quando houver dois caminhos.** Se duas implementações devem concordar (lista × GET, pré-filtro SQL × Cedar, agregado × modelo puro), escreva um `proptest` contra um modelo puro das regras. Casos rápidos no `test`, casos longos no job `perf`.

**R22. Desempenho tem teto, não só limite.** Testes de desempenho afirmam um teto bem abaixo do `transaction_timeout` (ex.: 1,5 s), imprimem o tempo medido e rodam no job `perf` (`#[ignore]`, `--run-ignored only`).

**R23. Banco real.** Testes de banco contra Postgres 17 real, nunca mock.

## Dependências e cadeia de suprimentos

**R24. Dependência nova:** aceitável se bem mantida, licença permissiva e sem alternativa razoável já no workspace. Justificar no PR em uma frase. Preferir RustCrypto, `ring` e crates já presentes.

**R25. Licenças:** o `allow` geral tem só licenças permissivas sem obrigação (MIT, Apache-2.0, BSD-3-Clause, ISC, Unicode-3.0, CDLA-Permissive-2.0). Licença nova permissiva de um crate isolado = exceção por crate. Copyleft (GPL, LGPL, AGPL, MPL) ou desconhecida = não usar a dependência.

**R26. `cargo vet`:** isenção nova justificada no PR; nunca apagar auditoria importada.

**R27. Criptografia:** só primitivas padrão (SHA-256, Ed25519, XChaCha20-Poly1305, HMAC-SHA-256). Nunca inventar construção. Domínio separado com prefixo versionado (`aprumo/<uso>/v1`). Comparação de segredo em tempo constante. Nada de relógio injetável em código de produção: o tempo vem do banco (`statement_timestamp()`) ou do sistema; testes envelhecem dados pelo papel dono do banco, nunca pelo papel do app.

**R28. Actions:** fixadas por SHA de commit com comentário da versão; nada de `pull_request_target`/`workflow_run`; permissões mínimas por job.

## Processo

**R29. Escopo:** o que não está no plano em execução vira pendência registrada no plano (com uma linha do porquê), não código. Exceção: correção de bug de segurança achado no caminho, que entra com teste.

**R30. Desenho atualizado junto.** Toda decisão que muda ou completa o desenho entra em `docs/design.md` no mesmo PR, e a versão do cabeçalho sobe (v18 → v19 ...) no primeiro PR que o mudar depois de uma release.

**R31. Docs públicas em inglês; planos, desenho e registros em português.**

---

## Dúvida nova (nenhuma regra cobre)

1. Liste as opções reais (2 a 4).
2. Elimine as que violam R1–R31 ou o desenho.
3. Entre as restantes, escolha pela ordem:
   1. a mais restritiva que ainda deixa o recurso usável (R1);
   2. a mais explícita (R13);
   3. a mais simples de explicar em uma frase;
   4. a que muda menos o que já está publicado.
4. Se a decisão muda API pública, formato persistido, ou uma garantia de segurança, peça a **dois** subagentes independentes (que não escreveram o código) para avaliar a escolha contra o desenho. Se os dois concordarem, siga. Se discordarem, fique com a opção mais restritiva das que eles aceitam; se nenhum aceitar nenhuma, a mais restritiva da lista.
5. Se a única opção aceitável **relaxa** uma garantia escrita, é a parada 5 de `docs/autonomia.md`.
6. Registre em `docs/decisoes.md` (formato em `docs/autonomia.md`) e no PR.
