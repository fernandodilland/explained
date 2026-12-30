# explained

[English](../README.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · **Français** · [Deutsch](README.de.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![crates.io downloads](https://img.shields.io/crates/d/explained?style=social&logo=rust)](https://crates.io/crates/explained)
[![docs.rs](https://img.shields.io/docsrs/explained?style=social&logo=docsdotrs)](https://docs.rs/explained)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/explained/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/explained/actions/workflows/ci.yml)

Vérifiez dans un test qu'une requête SQL utilise un index. Ce crate lit ce que dit `EXPLAIN` dans PostgreSQL,
MySQL, MariaDB et SQLite.

Sans index, une requête est rapide dans les tests, qui ont trois lignes, et lente en production, où il y en a
trois millions. Si quelqu'un modifie la requête ou supprime l'index, ce test échoue :

```text
the query could read whole tables:
  orders: fine, with orders_created
  events: READS events_kind WHOLE, because there is no condition for its first column, kind
```

(« `events_kind` est lu en entier, car il n'y a aucune condition sur sa première colonne, `kind` »)

## Utilisation

```sh
cargo add --dev explained
```

Il ne se connecte pas à la base de données : exécutez `EXPLAIN` avec la bibliothèque que vous utilisez. Les
exemples sont avec `sqlx` et `rusqlite`.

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

Avec peu de lignes, PostgreSQL lit toute la table **même s'il y a un index**. La fonction désactive cela,
uniquement pour son propre `EXPLAIN`. Avant PostgreSQL 16, écrivez les valeurs dans la requête, et non `$1`.

Si une table a plusieurs index, PostgreSQL peut en choisir un qui ne sert à rien quand il y a peu de lignes. Si
le résultat dit qu'une table est lue en entier et que vous savez qu'il existe un index pour cela, insérez
1 000 lignes et exécutez `ANALYZE`.

### MySQL et MariaDB

```rust
let plan: String = sqlx::query_scalar("EXPLAIN FORMAT=JSON SELECT * FROM orders WHERE customer = ?")
    .bind(2)
    .fetch_one(&mut db)
    .await?;
Plan::mysql(&plan)?.assert_indexed();
```

Dans MySQL 8.3 ou ultérieur, exécutez d'abord `SET explain_json_format_version = 1`. Si le résultat dit qu'une
table a peu de lignes, insérez-en 1 000.

### SQLite

```rust
let mut query = db.prepare("EXPLAIN QUERY PLAN SELECT * FROM orders WHERE customer = ?")?;
let lines: Vec<String> = query.query_map([2], |row| row.get("detail"))?.collect::<Result<_, _>>()?;
Plan::sqlite(&lines)?.assert_indexed();
```

### Exceptions

| Si | Utilisez |
|---|---|
| Certaines tables sont petites, ou vous voulez les lire en entier | `assert_indexed_except(&["states"])` |
| La requête a un `LIMIT`, dans MySQL, MariaDB ou SQLite | `with_limit()`, avant les autres |
| Vous voulez décider autre chose | `scans()`, qui donne la table, l'index et le problème |

## Ce qu'il trouve

Chercher « Index Scan » ou « Seq Scan » dans le texte du plan ne suffit pas. Ces requêtes lisent toute la
table, ou tout l'index :

| | Ce que dit le plan | Ce que dit ce crate |
|---|---|---|
| Un index sur `(kind, at)`, avec une condition sur `at` seulement | `Index Scan`, avec `Index Cond` | Il n'y a pas de condition sur `kind` |
| Un index sans condition | `Index Scan` | L'index est lu en entier |
| `deleted IS NULL AND note = 'x'`, avec un index des lignes non supprimées | `Index Scan` | L'index est lu en entier |
| `WHERE note = 'x' ORDER BY created LIMIT 2` | `Index Scan`, avec `Limit` | Tout pourrait être lu, si peu de lignes passent le filtre |
| `customer = 2 OR note = 'x'`, dans MariaDB | `possible_keys: orders_customer` | Avec peu de lignes, impossible d'en être sûr. Avec 1 000, aucun index n'est utile |
| `max(note)`, dans SQLite | `SEARCH orders` | Aucun index n'est utile |

## Avant de l'utiliser

- **Il dit si un index peut être utilisé, et non s'il suffit.** `created > 0` utilise un index, et lit presque
  toutes les lignes. `WHERE deleted IS NULL` aussi, s'il y a un index avec cette condition.
- Avec vos vraies données, la base peut décider de lire toute la table, car c'est plus rapide quand la requête a
  besoin de beaucoup de lignes. Ce crate ne connaît pas vos données.
- MySQL, MariaDB et SQLite ne disent pas dans le plan s'il y a un `LIMIT`. Sans `with_limit()`,
  `ORDER BY created LIMIT 20` échoue. Dans SQLite, ne l'utilisez pas si la requête a d'autres conditions, car le
  plan ne les montre pas non plus.
- **Il ne sait que ce que dit le plan.** `LIMIT 10 OFFSET 1000000` lui convient, et la base lit un million de
  lignes. Dans PostgreSQL, `DELETE FROM customers WHERE id = 2` lui convient aussi, mais si `orders` a une clé
  étrangère vers cette table sans index, chaque ligne supprimée fait lire `orders` en entier.
- Dans SQLite, MySQL et MariaDB, les tables portent le nom de leur alias. Dans SQLite, une sous-requête avec un
  alias ressemble à une table : mettez-la dans les exceptions.
- Dans SQLite, une table virtuelle, comme celles de FTS5, est toujours un problème : sans recherche, elle est lue
  en entier, et avec une recherche, on ne sait pas comment elle est lue. Mettez-la dans les exceptions.
- Dans SQLite, il dit qu'un index partiel est lu en entier, car le plan ne dit pas qu'il est partiel.
- PostgreSQL 18 peut sauter la première colonne d'un index si elle a peu de valeurs différentes. Ce crate dit que
  l'index est lu en entier.
- Il ne suggère pas d'index. Pour étudier une requête lente dans PostgreSQL, il y a
  [explainsql](https://crates.io/crates/explainsql). Pour vérifier toutes les requêtes d'un programme qui utilise
  `rusqlite`, il y a [runkon-sql-check](https://crates.io/crates/runkon-sql-check).

## Comment il est testé

Avec de vrais plans de PostgreSQL 15, 16 et 18, MariaDB 10.11, 11.8 et 12.3, MySQL 8.0 et 9.7, et SQLite 3.46 et
3.51. Avec 57 requêtes ou plus pour chacun, [un programme](../tests/plans/collect.py) a gardé le plan avec 3
lignes. Il a ensuite inséré 20 000 lignes, exécuté la requête et compté combien de lignes la base a lues, ou
combien de pages de l'index.

- Dans 6 seulement des 1 244 plans, il dit qu'une requête est bonne alors que la base a lu presque toute la
  table. C'est toujours la même requête : `WHERE deleted IS NULL`, avec l'index partiel mentionné plus haut.
- Il dit que 60 plans ne sont pas bons, alors qu'ils le sont. Ce sont les cas du `LIMIT` et du faible nombre de
  lignes mentionnés plus haut, et quelques cas rares, qui se trouvent [ici](../tests/real.rs).

## Version minimale de Rust prise en charge

Rust 1.88. Il ne dépend que de `serde_json`.

## Contribuer

Les signalements de bugs, les idées et les pull requests sont les bienvenus. Lisez d'abord
[CONTRIBUTING.md](../CONTRIBUTING.md), et utilisez les
[Discussions](https://github.com/fernandodilland/explained/discussions) pour vos questions.

## Licence

[explained](https://github.com/fernandodilland/explained) est distribué sous la [licence MIT](../LICENSE).
Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).
