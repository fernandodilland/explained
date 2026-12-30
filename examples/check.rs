//! Checks a plan that comes from the standard input. The database is the argument:
//!
//! ```sh
//! mysql -N -r -e "EXPLAIN FORMAT=JSON SELECT ..." | cargo run --example check mysql
//! sqlite3 -list app.db "EXPLAIN QUERY PLAN SELECT ..." | cargo run --example check sqlite
//! ```
//!
//! For PostgreSQL, the function has to be in the same connection:
//!
//! ```sh
//! (cargo run --example check postgres-function; echo "; select pg_temp.explained(\$\$SELECT ...\$\$)") \
//!     | psql -qAt | cargo run --example check postgres
//! ```
//!
//! Without an argument, it checks one of each that is here.

use explained::{Error, Plan};
use std::io::Read;

const POSTGRES: &str = r#"{
    "plan": [{"Plan": {
        "Node Type": "Index Scan", "Relation Name": "events",
        "Index Name": "events_kind", "Index Cond": "(at = 2)"
    }}],
    "indexes": [{"name": "events_kind", "columns": ["kind"], "where": null}]
}"#;

const MYSQL: &str = r#"{"query_block": {"table": {
    "table_name": "orders", "access_type": "ALL", "rows": 20000,
    "attached_condition": "orders.customer = 2 or orders.note = 'b'"
}}}"#;

const SQLITE: &str = "SEARCH o USING INDEX orders_created (created=?)
SEARCH c USING INTEGER PRIMARY KEY (rowid=?)";

fn main() -> Result<(), Error> {
    let Some(database) = std::env::args().nth(1) else {
        println!("PostgreSQL\n{}\n", Plan::postgres(POSTGRES)?);
        println!("MySQL\n{}\n", Plan::mysql(MYSQL)?);
        println!("SQLite\n{}", Plan::sqlite(SQLITE.lines())?);
        return Ok(());
    };
    if database == "postgres-function" {
        println!("{}", explained::POSTGRES);
        return Ok(());
    }
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .expect("the plan has to be text");
    let plan = match database.as_str() {
        "postgres" => Plan::postgres(&text)?,
        "sqlite" => Plan::sqlite(
            text.lines()
                .map(|line| line.trim_start_matches([' ', '|', '`', '-']))
                .filter(|line| *line != "QUERY PLAN"),
        )?,
        _ => Plan::mysql(&text)?,
    };
    println!("{plan}");
    Ok(())
}
