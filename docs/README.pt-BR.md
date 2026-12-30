# explained

[English](../README.md) · [Español](README.es.md) · **Português** · [Français](README.fr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![crates.io downloads](https://img.shields.io/crates/d/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![docs.rs](https://img.shields.io/docsrs/explained?style=social&logo=docsdotrs)](https://docs.rs/explained)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/explained/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/explained/actions/workflows/ci.yml)

Verifique em um teste que uma consulta SQL usa um índice. O crate lê o que o `EXPLAIN` diz no PostgreSQL,
no MySQL, no MariaDB e no SQLite.

Sem um índice, uma consulta é rápida nos testes, que têm três linhas, e lenta em produção, que tem três
milhões. Se alguém mudar a consulta ou remover o índice, este teste falha:

```text
the query could read whole tables:
  orders: fine, with orders_created
  events: READS events_kind WHOLE, because there is no condition for its first column, kind
```

(“lê `events_kind` inteiro, porque não há condição para a primeira coluna dele, `kind`”)

## Uso

```sh
cargo add --dev explained
```

Ele não se conecta ao banco de dados: execute o `EXPLAIN` com a biblioteca que você usa. Os exemplos são
com `sqlx` e `rusqlite`.

### PostgreSQL

```rust
use explained::Plan;

// Once in each connection.
sqlx::query(explained::POSTGRES).execute(&mut db).await?;

let plan: String = sqlx::query_scalar("SELECT pg_temp.explained($1)")
    .bind("SELECT * FROM orders WHERE customer = $1 ORDER BY created LIMIT 20")
    .fetch_one(&mut db)
    .await?;
Plan::postgres(&plan)?.assert_indexed();
```

Com poucas linhas, o PostgreSQL lê a tabela inteira **mesmo que exista um índice**. A função desliga isso,
só para o seu próprio `EXPLAIN`. Antes do PostgreSQL 16, escreva os valores na consulta, e não `$1`.

Se uma tabela tem vários índices, o PostgreSQL pode escolher um que não serve quando há poucas linhas. Se o
resultado diz que uma tabela é lida inteira e você sabe que há um índice para isso, insira 1.000 linhas e
execute `ANALYZE`.

### MySQL e MariaDB

```rust
let plan: String = sqlx::query_scalar("EXPLAIN FORMAT=JSON SELECT * FROM orders WHERE customer = ?")
    .bind(2)
    .fetch_one(&mut db)
    .await?;
Plan::mysql(&plan)?.assert_indexed();
```

No MySQL 8.3 ou posterior, execute antes `SET explain_json_format_version = 1`. Se o resultado diz que uma
tabela tem poucas linhas, insira 1.000.

### SQLite

```rust
let mut query = db.prepare("EXPLAIN QUERY PLAN SELECT * FROM orders WHERE customer = ?")?;
let lines: Vec<String> = query.query_map([2], |row| row.get("detail"))?.collect::<Result<_, _>>()?;
Plan::sqlite(&lines)?.assert_indexed();
```

### Exceções

| Se | Use |
|---|---|
| Algumas tabelas são pequenas, ou você quer lê-las inteiras | `assert_indexed_except(&["states"])` |
| A consulta tem um `LIMIT`, no MySQL, no MariaDB ou no SQLite | `with_limit()`, antes dos outros |
| Você quer decidir outra coisa | `scans()`, que traz a tabela, o índice e o problema |

## O que ele encontra

Procurar “Index Scan” ou “Seq Scan” no texto do plano não basta. Estas consultas leem a tabela inteira, ou o
índice inteiro:

| | O que o plano diz | O que este crate diz |
|---|---|---|
| Um índice de `(kind, at)`, só com uma condição para `at` | `Index Scan`, com `Index Cond` | Não há condição para `kind` |
| Um índice sem condição | `Index Scan` | Lê o índice inteiro |
| `deleted IS NULL AND note = 'x'`, com um índice das linhas não apagadas | `Index Scan` | Lê o índice inteiro |
| `WHERE note = 'x' ORDER BY created LIMIT 2` | `Index Scan`, com `Limit` | Poderia ler tudo, se poucas linhas passarem pelo filtro |
| `customer = 2 OR note = 'x'`, no MariaDB | `possible_keys: orders_customer` | Com poucas linhas, não dá para ter certeza. Com 1.000, nenhum índice serve |
| `max(note)`, no SQLite | `SEARCH orders` | Nenhum índice serve |

## Antes de usar

- **Ele diz se um índice pode ser usado, e não se ele basta.** `created > 0` usa um índice e lê quase todas as
  linhas. `WHERE deleted IS NULL` também, se houver um índice com essa condição.
- Com os seus dados reais, o banco pode decidir ler a tabela inteira, porque isso é mais rápido quando a
  consulta precisa de muitas linhas. Este crate não conhece os seus dados.
- MySQL, MariaDB e SQLite não dizem no plano se há um `LIMIT`. Sem `with_limit()`,
  `ORDER BY created LIMIT 20` falha. No SQLite, não o use se a consulta tiver outras condições, porque o plano
  também não as mostra.
- **Ele só sabe o que o plano diz.** `LIMIT 10 OFFSET 1000000` passa sem problema, e o banco lê um milhão de
  linhas. No PostgreSQL, `DELETE FROM customers WHERE id = 2` também passa, mas, se `orders` tiver uma chave
  estrangeira para essa tabela sem índice, cada linha apagada lê `orders` inteira.
- No SQLite, no MySQL e no MariaDB, as tabelas aparecem com o nome do alias. No SQLite, uma subconsulta com
  alias parece uma tabela: coloque-a nas exceções.
- No SQLite, uma tabela virtual, como as do FTS5, é sempre um problema: sem uma busca, ela é lida inteira e, com
  uma, não se sabe como é lida. Coloque-a nas exceções.
- No SQLite, ele diz que um índice parcial é lido inteiro, porque o plano não diz que ele é parcial.
- O PostgreSQL 18 consegue pular a primeira coluna de um índice se ela tiver poucos valores diferentes. Este
  crate diz que o índice é lido inteiro.
- Ele não sugere índices. Para estudar uma consulta lenta no PostgreSQL, existe o
  [explainsql](https://crates.io/crates/explainsql). Para verificar todas as consultas de um programa que usa
  `rusqlite`, existe o [runkon-sql-check](https://crates.io/crates/runkon-sql-check).

## Como é testado

Com planos reais do PostgreSQL 15, 16 e 18, do MariaDB 10.11, 11.8 e 12.3, do MySQL 8.0 e 9.7, e do SQLite
3.46 e 3.51. Com 57 consultas ou mais em cada um, [um programa](../tests/plans/collect.py) guardou o plano com 3
linhas. Depois inseriu 20.000 linhas, executou a consulta e contou quantas linhas o banco leu, ou quantas
páginas do índice.

- Em apenas 6 dos 1.244 planos, ele diz que uma consulta está bem e o banco leu quase a tabela inteira. É
  sempre a mesma consulta: `WHERE deleted IS NULL`, com o índice parcial mencionado acima.
- Ele diz que 60 planos não estão bem, mas estão. São os casos do `LIMIT` e das poucas linhas mencionados
  acima, e alguns raros, que estão [aqui](../tests/real.rs).

## Versão mínima de Rust suportada

Rust 1.88. Ele só depende do `serde_json`.

## Como contribuir

Relatos de bugs, ideias e pull requests são bem-vindos. Leia primeiro o
[CONTRIBUTING.md](../CONTRIBUTING.md) e use as
[Discussions](https://github.com/fernandodilland/explained/discussions) para perguntas.

## Licença

O [explained](https://github.com/fernandodilland/explained) é distribuído sob a [licença MIT](../LICENSE).
Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).
