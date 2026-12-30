# explained

[English](../README.md) · **Español** · [Português](README.pt-BR.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![crates.io downloads](https://img.shields.io/crates/d/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![docs.rs](https://img.shields.io/docsrs/explained?style=social&logo=docsdotrs)](https://docs.rs/explained)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/explained/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/explained/actions/workflows/ci.yml)

Comprueba en una prueba que una consulta SQL usa un índice. Lee lo que dice `EXPLAIN` en PostgreSQL,
MySQL, MariaDB y SQLite.

Sin un índice, una consulta es rápida en las pruebas, que tienen tres filas, y lenta en producción,
que tiene tres millones. Si alguien cambia la consulta o quita el índice, esta prueba falla:

```text
the query could read whole tables:
  orders: fine, with orders_created
  events: READS events_kind WHOLE, because there is no condition for its first column, kind
```

(«lee completo `events_kind`, porque no hay una condición para su primera columna, `kind`»)

## Cómo se usa

```sh
cargo add --dev explained
```

No se conecta a la base: corre `EXPLAIN` con la librería que uses. Estos son con `sqlx` y `rusqlite`.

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

Con pocas filas, PostgreSQL lee la tabla completa **aunque haya un índice**. La función lo apaga, solo
para su propio `EXPLAIN`. Antes de PostgreSQL 16, escribe los valores en la consulta, y no `$1`.

Si una tabla tiene varios índices, PostgreSQL puede elegir uno que no sirve cuando hay pocas filas. Si
dice que una tabla se lee completa y sabes que hay un índice para eso, inserta 1,000 filas y corre
`ANALYZE`.

### MySQL y MariaDB

```rust
let plan: String = sqlx::query_scalar("EXPLAIN FORMAT=JSON SELECT * FROM orders WHERE customer = ?")
    .bind(2)
    .fetch_one(&mut db)
    .await?;
Plan::mysql(&plan)?.assert_indexed();
```

En MySQL 8.3 o posterior, corre antes `SET explain_json_format_version = 1`. Si dice que una tabla
tiene pocas filas, inserta 1,000.

### SQLite

```rust
let mut query = db.prepare("EXPLAIN QUERY PLAN SELECT * FROM orders WHERE customer = ?")?;
let lines: Vec<String> = query.query_map([2], |row| row.get("detail"))?.collect::<Result<_, _>>()?;
Plan::sqlite(&lines)?.assert_indexed();
```

### Excepciones

| Si | Usa |
|---|---|
| Hay tablas chicas, o quieres leerlas completas | `assert_indexed_except(&["states"])` |
| La consulta tiene un `LIMIT`, en MySQL, MariaDB o SQLite | `with_limit()`, antes de lo demás |
| Quieres decidir otra cosa | `scans()`, que tiene la tabla, el índice y el problema |

## Qué encuentra

No basta con buscar «Index Scan» o «Seq Scan» en el texto del plan. Estas leen la tabla completa, o el
índice completo:

| | Qué dice el plan | Qué dice esta |
|---|---|---|
| Un índice de `(kind, at)`, solo con una condición para `at` | `Index Scan`, con `Index Cond` | No hay condición para `kind` |
| Un índice sin condición | `Index Scan` | Lo lee completo |
| `deleted IS NULL AND note = 'x'`, con un índice de los no borrados | `Index Scan` | Lo lee completo |
| `WHERE note = 'x' ORDER BY created LIMIT 2` | `Index Scan`, con `Limit` | Podría leerlo completo, si pocas filas pasan el filtro |
| `customer = 2 OR note = 'x'`, en MariaDB | `possible_keys: orders_customer` | Con pocas filas, no es seguro. Con 1,000, ningún índice sirve |
| `max(note)`, en SQLite | `SEARCH orders` | Ningún índice sirve |

## Antes de usarla

- **Dice si se puede usar un índice, y no si alcanza.** `created > 0` usa un índice, y lee casi todas
  las filas. `WHERE deleted IS NULL` también, si hay un índice con esa condición.
- Con tus datos reales, la base puede decidir leer la tabla completa, porque es más rápido si la
  consulta necesita muchas filas. Esta no conoce tus datos.
- MySQL, MariaDB y SQLite no dicen en el plan si hay un `LIMIT`. Sin `with_limit()`, falla
  `ORDER BY created LIMIT 20`. En SQLite, no lo uses si la consulta tiene otras condiciones, porque el
  plan tampoco las dice.
- **Solo sabe lo que dice el plan.** `LIMIT 10 OFFSET 1000000` le parece bien, y la base lee un millón de
  filas. En PostgreSQL, `DELETE FROM customers WHERE id = 2` también, pero si `orders` tiene una llave
  foránea hacia ella sin índice, cada fila que se borra lee `orders` completa.
- En SQLite, MySQL y MariaDB, las tablas tienen el nombre de su alias. En SQLite, una subconsulta con
  alias parece una tabla: ponla en las excepciones.
- En SQLite, una tabla virtual, como las de FTS5, siempre es un problema: sin una búsqueda, se lee
  completa, y con una, no se sabe cómo se lee. Ponla en las excepciones.
- En SQLite, dice que un índice parcial se lee completo, porque el plan no dice que es parcial.
- PostgreSQL 18 puede saltarse la primera columna de un índice si tiene pocos valores distintos. Esta
  dice que lo lee completo.
- No sugiere índices. Para estudiar una consulta lenta en PostgreSQL está
  [explainsql](https://crates.io/crates/explainsql). Para revisar las consultas de un programa que usa
  `rusqlite` está [runkon-sql-check](https://crates.io/crates/runkon-sql-check).

## Cómo se prueba

Con planes reales de PostgreSQL 15, 16 y 18, MariaDB 10.11, 11.8 y 12.3, MySQL 8.0 y 9.7, y SQLite 3.46 y
3.51. Con 57 consultas o más en cada una, [un programa](../tests/plans/collect.py) guardó el plan con 3
filas. Luego insertó 20,000, corrió la consulta y contó cuántas filas leyó la base, o cuántas páginas
del índice.

- Solo en 6 de los 1,244 planes dice que una consulta está bien y la base leyó casi la tabla completa.
  Son la misma consulta: `WHERE deleted IS NULL`, con el índice parcial de arriba.
- Dice que 60 planes no están bien, y sí lo están. Son los del `LIMIT` y las pocas filas de arriba, y
  algunos raros, que están [aquí](../tests/real.rs).

## Versión mínima de Rust

Rust 1.88. Solo depende de `serde_json`.

## Cómo contribuir

Los reportes de errores, las ideas y los pull requests son bienvenidos. Primero lee
[CONTRIBUTING.md](../CONTRIBUTING.md), y usa
[Discussions](https://github.com/fernandodilland/explained/discussions) para las preguntas.

## Licencia

[explained](https://github.com/fernandodilland/explained) se publica bajo la [licencia MIT](../LICENSE).
Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).
