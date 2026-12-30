# explained

**English** · [Español](docs/README.es.md) · [Português](docs/README.pt-BR.md) · [Français](docs/README.fr.md) · [Deutsch](docs/README.de.md) · [日本語](docs/README.ja.md) · [简体中文](docs/README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](LICENSE)
[![crates.io version](https://img.shields.io/crates/v/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![crates.io downloads](https://img.shields.io/crates/d/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![docs.rs](https://img.shields.io/docsrs/explained?style=social&logo=docsdotrs)](https://docs.rs/explained)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/explained/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/explained/actions/workflows/ci.yml)

Check in a test that a SQL query uses an index. It reads what `EXPLAIN` says in PostgreSQL, MySQL,
MariaDB and SQLite.

Without an index, a query is fast in the tests, which have three rows, and slow in production, which
has three million. If someone changes the query or removes the index, this test fails:

```text
the query could read whole tables:
  orders: fine, with orders_created
  events: READS events_kind WHOLE, because there is no condition for its first column, kind
```

## Usage

```sh
cargo add --dev explained
```

It does not connect to the database: run `EXPLAIN` with the library that you use. These are with
`sqlx` and `rusqlite`.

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

With few rows, PostgreSQL reads the whole table **even if there is an index**. The function turns that
off, only for its own `EXPLAIN`. Before PostgreSQL 16, write the values in the query, and not `$1`.

If a table has several indexes, PostgreSQL can choose one that is not useful when there are few rows.
If it says that a table is read whole and you know that there is an index for it, insert 1,000 rows and
run `ANALYZE`.

### MySQL and MariaDB

```rust
let plan: String = sqlx::query_scalar("EXPLAIN FORMAT=JSON SELECT * FROM orders WHERE customer = ?")
    .bind(2)
    .fetch_one(&mut db)
    .await?;
Plan::mysql(&plan)?.assert_indexed();
```

In MySQL 8.3 or later, run `SET explain_json_format_version = 1` first. If it says that a table has
few rows, insert 1,000 of them.

### SQLite

```rust
let mut query = db.prepare("EXPLAIN QUERY PLAN SELECT * FROM orders WHERE customer = ?")?;
let lines: Vec<String> = query.query_map([2], |row| row.get("detail"))?.collect::<Result<_, _>>()?;
Plan::sqlite(&lines)?.assert_indexed();
```

### Exceptions

| If | Use |
|---|---|
| Some tables are small, or you want to read them whole | `assert_indexed_except(&["states"])` |
| The query has a `LIMIT`, in MySQL, MariaDB or SQLite | `with_limit()`, before the others |
| You want to decide something else | `scans()`, which has the table, the index and the problem |

## What it finds

Looking for "Index Scan" or "Seq Scan" in the text of the plan is not enough. These read the whole
table, or the whole index:

| | What the plan says | What this says |
|---|---|---|
| An index of `(kind, at)`, only with a condition for `at` | `Index Scan`, with `Index Cond` | It has no condition for `kind` |
| An index without a condition | `Index Scan` | It reads it whole |
| `deleted IS NULL AND note = 'x'`, with an index of the rows that are not deleted | `Index Scan` | It reads it whole |
| `WHERE note = 'x' ORDER BY created LIMIT 2` | `Index Scan`, with `Limit` | It could read it whole, if few rows pass the filter |
| `customer = 2 OR note = 'x'`, in MariaDB | `possible_keys: orders_customer` | With few rows, it cannot be sure. With 1,000, no index is useful |
| `max(note)`, in SQLite | `SEARCH orders` | No index is useful |

## Before you use it

- **It says if an index can be used, and not if it is enough.** `created > 0` uses an index, and it
  reads almost all the rows. `WHERE deleted IS NULL` too, if there is an index with that condition.
- With your real data, the database can decide to read the whole table, because it is faster if the
  query needs many rows. This does not know your data.
- MySQL, MariaDB and SQLite do not say in the plan if there is a `LIMIT`. Without `with_limit()`,
  `ORDER BY created LIMIT 20` fails. In SQLite, do not use it if the query has other conditions,
  because the plan does not say them either.
- **It only knows what the plan says.** `LIMIT 10 OFFSET 1000000` is fine for it, and the database reads
  a million rows. In PostgreSQL, `DELETE FROM customers WHERE id = 2` is fine too, but if `orders` has a
  foreign key to it without an index, each row that is deleted reads `orders` whole.
- In SQLite, MySQL and MariaDB, the tables have the name of their alias. In SQLite, a subquery with an
  alias looks like a table: put it in the exceptions.
- In SQLite, a virtual table, such as the ones of FTS5, is always a problem: without a search, it is read
  whole, and with one, it is not known how it is read. Put it in the exceptions.
- In SQLite, it says that a partial index is read whole, because the plan does not say that it is
  partial.
- PostgreSQL 18 can skip over the first column of an index if it has few different values. This says
  that it reads it whole.
- It does not suggest indexes. To study a slow query in PostgreSQL, there is
  [explainsql](https://crates.io/crates/explainsql). To check all the queries of a program that uses
  `rusqlite`, there is [runkon-sql-check](https://crates.io/crates/runkon-sql-check).

## How it is tested

With real plans of PostgreSQL 15, 16 and 18, MariaDB 10.11, 11.8 and 12.3, MySQL 8.0 and 9.7, and SQLite
3.46 and 3.51. With 57 queries or more in each one, [a program](tests/plans/collect.py) kept the plan
with 3 rows. Then it inserted 20,000 rows, ran the query and counted how many rows the database read,
or how many pages of the index.

- In only 6 of the 1,244 plans, it says that a query is fine and the database read almost the whole
  table. They are the same query: `WHERE deleted IS NULL`, with the partial index from above.
- It says that 60 plans are not fine, but they are. They are the ones with `LIMIT` and few rows from
  above, and some rare ones, which are [here](tests/real.rs).

## Minimum supported Rust version

Rust 1.88. It only depends on `serde_json`.

## Contributing

Bug reports, ideas and pull requests are welcome. Read
[CONTRIBUTING.md](CONTRIBUTING.md) first, and use
[Discussions](https://github.com/fernandodilland/explained/discussions) for questions.

## License

[explained](https://github.com/fernandodilland/explained) is released under the [MIT license](LICENSE).
Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).
