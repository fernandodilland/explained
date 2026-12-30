# explained

[English](../README.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · [Français](README.fr.md) · **Deutsch** · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![crates.io downloads](https://img.shields.io/crates/d/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![docs.rs](https://img.shields.io/docsrs/explained?style=social&logo=docsdotrs)](https://docs.rs/explained)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/explained/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/explained/actions/workflows/ci.yml)

Prüfe in einem Test, dass eine SQL-Abfrage einen Index benutzt. Das Crate liest, was `EXPLAIN` in PostgreSQL,
MySQL, MariaDB und SQLite ausgibt.

Ohne Index ist eine Abfrage in den Tests schnell, denn dort gibt es drei Zeilen, und in Produktion langsam, denn
dort sind es drei Millionen. Ändert jemand die Abfrage oder entfernt den Index, schlägt dieser Test fehl:

```text
the query could read whole tables:
  orders: fine, with orders_created
  events: READS events_kind WHOLE, because there is no condition for its first column, kind
```

(„`events_kind` wird ganz gelesen, weil es für seine erste Spalte, `kind`, keine Bedingung gibt“)

## Verwendung

```sh
cargo add --dev explained
```

Es verbindet sich nicht mit der Datenbank: Führe `EXPLAIN` mit der Bibliothek aus, die du benutzt. Die Beispiele
verwenden `sqlx` und `rusqlite`.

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

Bei wenigen Zeilen liest PostgreSQL die ganze Tabelle, **auch wenn es einen Index gibt**. Die Funktion schaltet
das ab, nur für ihr eigenes `EXPLAIN`. Vor PostgreSQL 16 schreibst du die Werte in die Abfrage, nicht `$1`.

Hat eine Tabelle mehrere Indizes, kann PostgreSQL bei wenigen Zeilen einen wählen, der nichts nützt. Heißt es,
eine Tabelle werde ganz gelesen, und du weißt, dass es dafür einen Index gibt, dann füge 1.000 Zeilen ein und
führe `ANALYZE` aus.

### MySQL und MariaDB

```rust
let plan: String = sqlx::query_scalar("EXPLAIN FORMAT=JSON SELECT * FROM orders WHERE customer = ?")
    .bind(2)
    .fetch_one(&mut db)
    .await?;
Plan::mysql(&plan)?.assert_indexed();
```

Führe in MySQL 8.3 oder neuer zuerst `SET explain_json_format_version = 1` aus. Heißt es, eine Tabelle habe
wenige Zeilen, füge 1.000 ein.

### SQLite

```rust
let mut query = db.prepare("EXPLAIN QUERY PLAN SELECT * FROM orders WHERE customer = ?")?;
let lines: Vec<String> = query.query_map([2], |row| row.get("detail"))?.collect::<Result<_, _>>()?;
Plan::sqlite(&lines)?.assert_indexed();
```

### Ausnahmen

| Wenn | Nimm |
|---|---|
| Manche Tabellen klein sind oder du sie ganz lesen willst | `assert_indexed_except(&["states"])` |
| Die Abfrage ein `LIMIT` hat, in MySQL, MariaDB oder SQLite | `with_limit()`, vor den anderen |
| Du etwas anderes entscheiden willst | `scans()` mit Tabelle, Index und Problem |

## Was es findet

Im Text des Plans nach „Index Scan“ oder „Seq Scan“ zu suchen, reicht nicht. Diese Abfragen lesen die ganze
Tabelle oder den ganzen Index:

| | Was der Plan sagt | Was dieses Crate sagt |
|---|---|---|
| Ein Index auf `(kind, at)`, mit einer Bedingung nur für `at` | `Index Scan`, mit `Index Cond` | Es gibt keine Bedingung für `kind` |
| Ein Index ohne Bedingung | `Index Scan` | Er wird ganz gelesen |
| `deleted IS NULL AND note = 'x'`, mit einem Index der nicht gelöschten Zeilen | `Index Scan` | Er wird ganz gelesen |
| `WHERE note = 'x' ORDER BY created LIMIT 2` | `Index Scan`, mit `Limit` | Er könnte ganz gelesen werden, wenn wenige Zeilen den Filter passieren |
| `customer = 2 OR note = 'x'`, in MariaDB | `possible_keys: orders_customer` | Bei wenigen Zeilen ist es nicht sicher. Bei 1.000 nützt kein Index |
| `max(note)`, in SQLite | `SEARCH orders` | Kein Index nützt |

## Bevor du es verwendest

- **Es sagt, ob ein Index benutzt werden kann, nicht, ob er ausreicht.** `created > 0` benutzt einen Index und
  liest fast alle Zeilen. `WHERE deleted IS NULL` auch, wenn es einen Index mit dieser Bedingung gibt.
- Mit deinen echten Daten kann die Datenbank entscheiden, die ganze Tabelle zu lesen, weil das schneller ist, wenn
  die Abfrage viele Zeilen braucht. Dieses Crate kennt deine Daten nicht.
- MySQL, MariaDB und SQLite sagen im Plan nicht, ob es ein `LIMIT` gibt. Ohne `with_limit()` schlägt
  `ORDER BY created LIMIT 20` fehl. Verwende es in SQLite nicht, wenn die Abfrage weitere Bedingungen hat, denn der
  Plan nennt auch diese nicht.
- **Es weiß nur, was der Plan sagt.** `LIMIT 10 OFFSET 1000000` ist für das Crate in Ordnung, und die Datenbank
  liest eine Million Zeilen. In PostgreSQL ist auch `DELETE FROM customers WHERE id = 2` in Ordnung, aber wenn
  `orders` einen Fremdschlüssel darauf ohne Index hat, wird für jede gelöschte Zeile `orders` ganz gelesen.
- In SQLite, MySQL und MariaDB tragen die Tabellen den Namen ihres Alias. In SQLite sieht eine Unterabfrage mit
  Alias wie eine Tabelle aus: Nimm sie in die Ausnahmen auf.
- In SQLite ist eine virtuelle Tabelle, etwa von FTS5, immer ein Problem: Ohne Suche wird sie ganz gelesen, und mit
  einer Suche ist nicht bekannt, wie sie gelesen wird. Nimm sie in die Ausnahmen auf.
- In SQLite heißt es, ein partieller Index werde ganz gelesen, weil der Plan nicht sagt, dass er partiell ist.
- PostgreSQL 18 kann die erste Spalte eines Index überspringen, wenn sie wenige verschiedene Werte hat. Dieses Crate
  sagt, dass er ganz gelesen wird.
- Es schlägt keine Indizes vor. Um eine langsame Abfrage in PostgreSQL zu untersuchen, gibt es
  [explainsql](https://crates.io/crates/explainsql). Um alle Abfragen eines Programms zu prüfen, das `rusqlite`
  benutzt, gibt es [runkon-sql-check](https://crates.io/crates/runkon-sql-check).

## Wie es getestet wird

Mit echten Plänen von PostgreSQL 15, 16 und 18, MariaDB 10.11, 11.8 und 12.3, MySQL 8.0 und 9.7 sowie SQLite 3.46
und 3.51. Mit jeweils mindestens 57 Abfragen speicherte [ein Programm](../tests/plans/collect.py) den Plan bei 3
Zeilen. Dann fügte es 20.000 Zeilen ein, führte die Abfrage aus und zählte, wie viele Zeilen die Datenbank las oder
wie viele Seiten des Index.

- Nur bei 6 der 1.244 Pläne heißt es, eine Abfrage sei in Ordnung, obwohl die Datenbank fast die ganze Tabelle las.
  Es ist immer dieselbe Abfrage: `WHERE deleted IS NULL`, mit dem oben genannten partiellen Index.
- Bei 60 Plänen heißt es, sie seien nicht in Ordnung, obwohl sie es sind. Es sind die oben genannten Fälle mit
  `LIMIT` und wenigen Zeilen und einige seltene, die [hier](../tests/real.rs) stehen.

## Minimal unterstützte Rust-Version

Rust 1.88. Es hängt nur von `serde_json` ab.

## Mitwirken

Fehlerberichte, Ideen und Pull Requests sind willkommen. Lies zuerst [CONTRIBUTING.md](../CONTRIBUTING.md) und
nutze die [Discussions](https://github.com/fernandodilland/explained/discussions) für Fragen.

## Lizenz

[explained](https://github.com/fernandodilland/explained) wird unter der [MIT-Lizenz](../LICENSE) veröffentlicht.
Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).
