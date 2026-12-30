//! The plans of MySQL (<https://dev.mysql.com/doc/refman/8.4/en/explain-output.html>) and MariaDB
//! (<https://mariadb.com/kb/en/explain-format-json/>).

use crate::{Error, Problem, Scan};
use serde_json::Value;

/// With fewer rows, the whole table can be faster than an index.
const ENOUGH_ROWS: f64 = 1000.0;

/// The ones that are about the query, and not about the rows that there are now.
const MESSAGES: [&str; 5] = [
    "No tables used",
    "Select tables optimized away",
    "Impossible WHERE",
    "Impossible HAVING",
    "Zero limit",
];

pub(crate) fn read(json: &str) -> Result<Vec<Scan>, Error> {
    let value: Value = serde_json::from_str(json)?;
    if value.get("query_block").is_none() {
        return Err(Error::NotAPlan(
            "use EXPLAIN FORMAT=JSON and, in MySQL 8.3 or later, SET explain_json_format_version = 1",
        ));
    }
    let mut scans = Vec::new();
    visit(&value, false, None, &mut scans)?;
    Ok(scans)
}

/// All the tables that are inside, at any depth. The rows can be sorted later, and they can be the ones
/// of a subquery, which a recursive one reads too.
fn visit(
    value: &Value,
    is_sorted: bool,
    subquery: Option<&str>,
    scans: &mut Vec<Scan>,
) -> Result<(), Error> {
    match value {
        Value::Object(object) => {
            if let Some(message) = value["message"].as_str()
                && !MESSAGES.contains(&message)
            {
                return Err(Error::NotPlanned(message.to_owned()));
            }
            let name = value["table_name"].as_str();
            if subquery.is_none() || name != subquery {
                scans.extend(table(value, is_sorted));
            }
            let subquery = name.or(subquery);
            for (key, child) in object {
                let is_sorted = match key.as_str() {
                    "query_block" => false,
                    "filesort" => true,
                    _ => is_sorted || object.get("using_filesort") == Some(&Value::Bool(true)),
                };
                visit(child, is_sorted, subquery, scans)?;
            }
        }
        Value::Array(array) => {
            for child in array {
                visit(child, is_sorted, subquery, scans)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn table(value: &Value, is_sorted: bool) -> Option<Scan> {
    let table = value["table_name"].as_str()?;
    // The result of another part of the query, or the table in which it writes.
    if table.starts_with('<')
        || value.get("materialized_from_subquery").is_some()
        || value.get("insert").is_some()
        // In MariaDB, `INSERT` with values only has the name.
        || value.as_object().is_some_and(|object| object.len() == 1)
    {
        return None;
    }
    let access = value["access_type"].as_str().unwrap_or("no access type");
    let rows = value.get("rows").or(value.get("rows_examined_per_scan"));
    let has_few_rows = rows
        .and_then(Value::as_f64)
        .is_none_or(|rows| rows < ENOUGH_ROWS);
    let could_use_index = is_sorted || value.get("possible_keys").is_some();
    // In MariaDB, they have a prefix if the rows are joined with a hash.
    let problem = match access.trim_start_matches("hash_") {
        "ALL" | "index" if has_few_rows && could_use_index => Some(Problem::FewRows),
        "ALL" => Some(Problem::NoIndex),
        "index" => Some(Problem::WholeIndex),
        // It has only one row.
        "system" => Some(Problem::FewRows),
        "const" | "eq_ref" | "ref" | "ref_or_null" | "range" | "index_merge" | "fulltext"
        | "unique_subquery" | "index_subquery" => None,
        _ => Some(Problem::Unknown(access.to_owned())),
    };
    let text = |key: &str| value[key].as_str().map(str::to_owned);
    Some(Scan {
        table: table.to_owned(),
        index: text("key"),
        filter: text("attached_condition"),
        problem,
    })
}
