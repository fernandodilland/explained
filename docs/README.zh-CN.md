# explained

[English](../README.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md) · **简体中文**

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![crates.io downloads](https://img.shields.io/crates/d/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![docs.rs](https://img.shields.io/docsrs/explained?style=social&logo=docsdotrs)](https://docs.rs/explained)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/explained/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/explained/actions/workflows/ci.yml)

在测试中检查 SQL 查询是否使用索引。它读取 PostgreSQL、MySQL、MariaDB 和 SQLite 的 `EXPLAIN` 结果。

没有索引时，查询在只有三行数据的测试中很快，在有三百万行数据的生产环境中却很慢。如果有人改了查询或删掉了索引，这个测试就会失败：

```text
the query could read whole tables:
  orders: fine, with orders_created
  events: READS events_kind WHOLE, because there is no condition for its first column, kind
```

（意思是：“会读取整个 `events_kind`，因为它的第一列 `kind` 没有对应的条件”）

## 用法

```sh
cargo add --dev explained
```

它不连接数据库：请用你自己的库来执行 `EXPLAIN`。下面是使用 `sqlx` 和 `rusqlite` 的例子。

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

行数很少时，**即使有索引**，PostgreSQL 也会读取整张表。这个函数会关闭这种行为，但只对它自己执行的 `EXPLAIN` 有效。在 PostgreSQL 16 之前的版本中，请把值直接写进查询，不要用 `$1`。

如果一张表有多个索引，行数很少时，PostgreSQL 可能会选中一个没有用的索引。如果结果说某张表会被整个读取，而你知道有合适的索引，请插入 1,000 行并执行 `ANALYZE`。

### MySQL 和 MariaDB

```rust
let plan: String = sqlx::query_scalar("EXPLAIN FORMAT=JSON SELECT * FROM orders WHERE customer = ?")
    .bind(2)
    .fetch_one(&mut db)
    .await?;
Plan::mysql(&plan)?.assert_indexed();
```

在 MySQL 8.3 或更高版本中，请先执行 `SET explain_json_format_version = 1`。如果结果说某张表的行数很少，请插入 1,000 行。

### SQLite

```rust
let mut query = db.prepare("EXPLAIN QUERY PLAN SELECT * FROM orders WHERE customer = ?")?;
let lines: Vec<String> = query.query_map([2], |row| row.get("detail"))?.collect::<Result<_, _>>()?;
Plan::sqlite(&lines)?.assert_indexed();
```

### 例外

| 如果 | 请用 |
|---|---|
| 有些表很小，或者你就是想读取整张表 | `assert_indexed_except(&["states"])` |
| 在 MySQL、MariaDB 或 SQLite 中，查询带有 `LIMIT` | `with_limit()`，放在其他调用之前 |
| 你想按别的标准判断 | `scans()`，其中有表、索引和问题 |

## 它能发现什么

只在执行计划的文本里查找“Index Scan”或“Seq Scan”是不够的。下面这些查询会读取整张表或整个索引：

| | 执行计划怎么说 | 本 crate 怎么说 |
|---|---|---|
| `(kind, at)` 上的索引，但只有 `at` 的条件 | `Index Scan`，带 `Index Cond` | 没有 `kind` 的条件 |
| 没有条件的索引 | `Index Scan` | 会读取整个索引 |
| `deleted IS NULL AND note = 'x'`，索引只包含未删除的行 | `Index Scan` | 会读取整个索引 |
| `WHERE note = 'x' ORDER BY created LIMIT 2` | `Index Scan`，带 `Limit` | 如果通过过滤的行很少，可能会读取整个索引 |
| MariaDB 中的 `customer = 2 OR note = 'x'` | `possible_keys: orders_customer` | 行数很少时无法确定。有 1,000 行时，没有可用的索引 |
| SQLite 中的 `max(note)` | `SEARCH orders` | 没有可用的索引 |

## 使用之前

- **它说明的是索引能不能用，而不是够不够用。** `created > 0` 会使用索引，却几乎读取所有行。如果有带该条件的索引，`WHERE deleted IS NULL` 也是如此。
- 面对你的真实数据，数据库可能会决定读取整张表，因为查询需要很多行时这样更快。本 crate 不了解你的数据。
- MySQL、MariaDB 和 SQLite 的执行计划不会说明是否有 `LIMIT`。不加 `with_limit()` 时，`ORDER BY created LIMIT 20` 会失败。在 SQLite 中，如果查询还有其他条件，请不要使用它，因为执行计划也不会说明这些条件。
- **它只知道执行计划里写了什么。** 它认为 `LIMIT 10 OFFSET 1000000` 没有问题，而数据库会读取一百万行。在 PostgreSQL 中，它认为 `DELETE FROM customers WHERE id = 2` 也没有问题，但如果 `orders` 有一个指向该表且没有索引的外键，那么每删除一行都会读取整张 `orders` 表。
- 在 SQLite、MySQL 和 MariaDB 中，表显示的是它的别名。在 SQLite 中，带别名的子查询看起来就像一张表：请把它放进例外。
- 在 SQLite 中，虚拟表（例如 FTS5 的表）总会被视为问题：没有搜索时会读取整张表，有搜索时则无法知道它是怎么读取的。请把它放进例外。
- 在 SQLite 中，它会说部分索引被整个读取，因为执行计划不会说明这是部分索引。
- 如果索引的第一列只有很少的不同值，PostgreSQL 18 可以跳过这一列。本 crate 会说整个索引都被读取。
- 它不会建议创建索引。要研究 PostgreSQL 中的慢查询，可以用 [explainsql](https://crates.io/crates/explainsql)。要检查一个使用 `rusqlite` 的程序的所有查询，可以用 [runkon-sql-check](https://crates.io/crates/runkon-sql-check)。

## 它是如何测试的

使用 PostgreSQL 15、16 和 18，MariaDB 10.11、11.8 和 12.3，MySQL 8.0 和 9.7，以及 SQLite 3.46 和 3.51 的真实执行计划。每个版本有 57 个或更多查询，[一个程序](../tests/plans/collect.py)保存了表中只有 3 行时的执行计划，然后插入 20,000 行，执行查询，并统计数据库读取了多少行，或者读取了索引的多少页。

- 在 1,244 个执行计划中，只有 6 个是它说没有问题，而数据库几乎读取了整张表。它们是同一个查询：`WHERE deleted IS NULL`，使用上面提到的部分索引。
- 有 60 个执行计划，它说有问题，其实没有。它们就是上面提到的 `LIMIT` 和行数很少的情况，还有一些罕见的情况，列在[这里](../tests/real.rs)。

## 最低支持的 Rust 版本

Rust 1.88。它只依赖 `serde_json`。

## 参与贡献

欢迎提交 bug 报告、想法和 pull request。请先阅读 [CONTRIBUTING.md](../CONTRIBUTING.md)，有问题请到 [Discussions](https://github.com/fernandodilland/explained/discussions) 提问。

## 许可证

[explained](https://github.com/fernandodilland/explained) 基于 [MIT 许可证](../LICENSE)发布。Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland)。
