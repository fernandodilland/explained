# explained

[English](../README.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · **日本語** · [简体中文](README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![crates.io downloads](https://img.shields.io/crates/d/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![docs.rs](https://img.shields.io/docsrs/explained?style=social&logo=docsdotrs)](https://docs.rs/explained)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/explained/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/explained/actions/workflows/ci.yml)

SQL クエリがインデックスを使うことをテストで確認します。PostgreSQL、MySQL、MariaDB、SQLite の `EXPLAIN` の結果を読み取ります。

インデックスがないと、クエリは 3 行しかないテストでは速く、300 万行ある本番では遅くなります。誰かがクエリを変えたりインデックスを削除したりすると、このテストが失敗します。

```text
the query could read whole tables:
  orders: fine, with orders_created
  events: READS events_kind WHOLE, because there is no condition for its first column, kind
```

（「先頭の列 `kind` に対する条件がないため、`events_kind` を全部読みます」という意味です）

## 使い方

```sh
cargo add --dev explained
```

データベースには接続しません。`EXPLAIN` は、お使いのライブラリで実行してください。以下は `sqlx` と `rusqlite` の例です。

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

行が少ないと、PostgreSQL は**インデックスがあっても**テーブル全体を読みます。この関数は、自分が実行する `EXPLAIN` に限ってその動作を無効にします。PostgreSQL 16 より前では、`$1` ではなく値をクエリに直接書いてください。

テーブルに複数のインデックスがある場合、行が少ないと、PostgreSQL が役に立たないものを選ぶことがあります。使えるインデックスがあるはずなのにテーブル全体を読むと報告されたら、1,000 行を挿入して `ANALYZE` を実行してください。

### MySQL と MariaDB

```rust
let plan: String = sqlx::query_scalar("EXPLAIN FORMAT=JSON SELECT * FROM orders WHERE customer = ?")
    .bind(2)
    .fetch_one(&mut db)
    .await?;
Plan::mysql(&plan)?.assert_indexed();
```

MySQL 8.3 以降では、先に `SET explain_json_format_version = 1` を実行してください。テーブルの行が少ないと報告されたら、1,000 行を挿入してください。

### SQLite

```rust
let mut query = db.prepare("EXPLAIN QUERY PLAN SELECT * FROM orders WHERE customer = ?")?;
let lines: Vec<String> = query.query_map([2], |row| row.get("detail"))?.collect::<Result<_, _>>()?;
Plan::sqlite(&lines)?.assert_indexed();
```

### 例外

| 状況 | 使うもの |
|---|---|
| 小さいテーブルがある、または全体を読みたいテーブルがある | `assert_indexed_except(&["states"])` |
| MySQL、MariaDB、SQLite で、クエリに `LIMIT` がある | ほかの呼び出しの前に `with_limit()` |
| 別の基準で判断したい | `scans()`。テーブル、インデックス、問題が分かります |

## 見つけられるもの

実行計画の文字列から「Index Scan」や「Seq Scan」を探すだけでは不十分です。次のクエリは、テーブル全体、またはインデックス全体を読みます。

| | 実行計画の内容 | このクレートの判定 |
|---|---|---|
| `(kind, at)` のインデックスで、条件が `at` だけ | `Index Scan`、`Index Cond` あり | `kind` に対する条件がない |
| 条件なしのインデックス | `Index Scan` | インデックス全体を読む |
| `deleted IS NULL AND note = 'x'` で、削除されていない行のインデックスがある | `Index Scan` | インデックス全体を読む |
| `WHERE note = 'x' ORDER BY created LIMIT 2` | `Index Scan`、`Limit` あり | フィルターを通る行が少なければ、全体を読む可能性がある |
| MariaDB での `customer = 2 OR note = 'x'` | `possible_keys: orders_customer` | 行が少ないと断定できない。1,000 行あれば、役立つインデックスはないと分かる |
| SQLite での `max(note)` | `SEARCH orders` | 役立つインデックスがない |

## 使う前に

- **分かるのは、インデックスを使えるかどうかであり、それで十分かどうかではありません。** `created > 0` はインデックスを使いますが、ほぼすべての行を読みます。`WHERE deleted IS NULL` も、その条件のインデックスがあれば同じです。
- 実際のデータでは、データベースがテーブル全体を読むことを選ぶ場合があります。多くの行が必要なクエリでは、そのほうが速いからです。このクレートは実際のデータを知りません。
- MySQL、MariaDB、SQLite の実行計画には、`LIMIT` の有無が書かれていません。`with_limit()` を付けないと、`ORDER BY created LIMIT 20` は失敗します。SQLite では、ほかの条件があるクエリには使わないでください。その条件も実行計画に書かれないからです。
- **分かるのは、実行計画に書かれていることだけです。** `LIMIT 10 OFFSET 1000000` は問題なしと判定されますが、データベースは 100 万行を読みます。PostgreSQL では `DELETE FROM customers WHERE id = 2` も問題なしになりますが、`orders` にインデックスのない外部キーがあってこのテーブルを参照していると、1 行削除するたびに `orders` 全体を読みます。
- SQLite、MySQL、MariaDB では、テーブルは別名で表示されます。SQLite では、別名の付いたサブクエリがテーブルのように見えます。例外に入れてください。
- SQLite では、FTS5 などの仮想テーブルは常に問題として扱われます。検索がなければ全体を読み、検索があってもどう読むかは分かりません。例外に入れてください。
- SQLite では、部分インデックスは全体を読むと判定されます。部分インデックスであることが実行計画に書かれないからです。
- PostgreSQL 18 は、インデックスの先頭の列に異なる値が少なければ、その列を飛ばして検索できます。このクレートは、全体を読むと判定します。
- インデックスの提案はしません。PostgreSQL の遅いクエリを調べるには [explainsql](https://crates.io/crates/explainsql) があります。`rusqlite` を使うプログラムのすべてのクエリを調べるには [runkon-sql-check](https://crates.io/crates/runkon-sql-check) があります。

## テスト方法

PostgreSQL 15、16、18、MariaDB 10.11、11.8、12.3、MySQL 8.0、9.7、SQLite 3.46、3.51 の実際の実行計画を使います。それぞれ 57 個以上のクエリについて、[プログラム](../tests/plans/collect.py)が 3 行のときの実行計画を保存しました。その後 20,000 行を挿入してクエリを実行し、データベースが読んだ行数、またはインデックスのページ数を数えました。

- 1,244 件の実行計画のうち、問題なしと判定したのにデータベースがテーブルのほぼ全体を読んだものは 6 件だけです。すべて同じクエリで、先ほどの部分インデックスがある `WHERE deleted IS NULL` です。
- 60 件は、実際には問題がないのに問題ありと判定します。先ほどの `LIMIT` と行が少ない場合のほか、まれなものがいくつかあります。一覧は[こちら](../tests/real.rs)です。

## サポートする最小の Rust バージョン

Rust 1.88 です。依存するのは `serde_json` だけです。

## コントリビューション

バグ報告、アイデア、プルリクエストを歓迎します。まず [CONTRIBUTING.md](../CONTRIBUTING.md) をお読みください。質問には [Discussions](https://github.com/fernandodilland/explained/discussions) をご利用ください。

## ライセンス

[explained](https://github.com/fernandodilland/explained) は [MIT ライセンス](../LICENSE)の下で公開されています。Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).
