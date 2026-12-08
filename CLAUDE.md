# CLAUDE.md

Regras para quem escreve código neste repositório (pessoas e agentes).

A referência de comportamento é `docs/design.md`. O plano de construção é `docs/plan.md`. Quando os dois divergirem, o desenho vence; quando o desenho for ambíguo, pare e pergunte antes de decidir.

## Regras de código
- Rust 2024, `unsafe` proibido, `unwrap`/`expect`/`panic` negados pelo lint do workspace. Erros com tipos próprios (`thiserror`), nunca `String`.
- **Guard clauses e early return.** Nada de `if` aninhado além de dois níveis.
- **Localidade:** o comportamento de uma ação se entende num único arquivo. Prefira código explícito e repetido a camadas genéricas. Tipos podem ser compartilhados; comportamento não vira abstração.
- Nada de mágica: todo limite, prazo e teto aparece escrito (constante nomeada ou `base.toml`), nunca um padrão escondido.
- Nada de produto privado entra aqui. Exemplos são genéricos (banco, pedidos, aprovação).
- Docs públicas (`///`, `//!`, README) em inglês. Comentários internos podem ser em português.

## Fluxo
- Um branch e um PR por marco (`m<N>-<nome>`, a partir da `main`). Nunca push direto na `main`. Nunca publicar no crates.io à mão.
- Testes de ataque (garantias de segurança) escritos **antes** da implementação.
- Testes de banco rodam contra Postgres 17 real, nunca mock.
- Antes de pedir merge, uma revisão independente compara o diff com `docs/design.md`.

## Verificação padrão
```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked
cargo test --workspace --doc --locked
cargo deny check
cargo vet --locked
cargo run -p bank --features base --bin base --locked -- check --src examples/bank/src --policies examples/bank/policies.cedar
```

Os testes de banco leem `APRUMO_TEST_DATABASE_URL`, e falham (não pulam) se ela não estiver definida:
```bash
docker run -d --rm -p 5432:5432 -e POSTGRES_PASSWORD=postgres postgres:17
export APRUMO_TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres
```
