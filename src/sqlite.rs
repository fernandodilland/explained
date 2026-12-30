//! The plans of SQLite: <https://www.sqlite.org/eqp.html>.

use crate::{Error, Problem, Scan};

/// The ones of SQLite that return rows and do not read a table.
const FUNCTIONS: [&str; 5] = [
    "generate_series",
    "json_each",
    "json_tree",
    "jsonb_each",
    "jsonb_tree",
];

pub(crate) fn read(details: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Vec<Scan>, Error> {
    let mut scans: Vec<Scan> = Vec::new();
    let mut subqueries: Vec<String> = Vec::new();
    let mut is_plan = false;
    let mut is_step = false;
    for line in details {
        let line = line.as_ref();
        let (what, rest) = line.split_once(' ').unwrap_or((line, ""));
        match what {
            "SCAN" | "SEARCH" => {
                is_plan = true;
                let scan = scan(rest, what == "SEARCH");
                // Each step of a recursive subquery reads it once.
                if is_step
                    && scan
                        .as_ref()
                        .is_some_and(|scan| subqueries.contains(&scan.table))
                {
                    is_step = false;
                } else {
                    scans.extend(scan);
                }
            }
            "RECURSIVE" => is_step = true,
            "CO-ROUTINE" | "MATERIALIZE" => subqueries.push(rest.to_owned()),
            // How it sorts, joins... New versions have new ones.
            _ => {}
        }
    }
    if !is_plan {
        return Err(Error::NotAPlan(
            "use the column detail of EXPLAIN QUERY PLAN, and if it has no rows, the query does not read a table",
        ));
    }
    // It is read after it is made. If it has the name of a table, the others can be of the table.
    for subquery in subqueries {
        if let Some(last) = scans.iter().rposition(|scan| scan.table == subquery) {
            scans.remove(last);
        }
    }
    Ok(scans)
}

/// What is after `SCAN` or `SEARCH`, such as `orders USING INDEX orders_customer (customer=?)`.
fn scan(rest: &str, is_search: bool) -> Option<Scan> {
    if let Some((table, how)) = rest.split_once(" VIRTUAL TABLE INDEX ") {
        return virtual_table(table, how);
    }
    // They are not in a table.
    if rest.ends_with("CONSTANT ROW")
        || rest.ends_with("CONSTANT ROWS")
        || rest.starts_with('(')
        || rest.starts_with("SUBQUERY ")
    {
        return None;
    }
    let rest = rest.trim_end_matches(" LEFT-JOIN");
    let (table, using) = match rest.split_once(" USING ") {
        Some((table, using)) => (table, Some(using)),
        None => (rest, None),
    };
    let index = using.and_then(|using| {
        if using.contains("PRIMARY KEY") {
            return Some("PRIMARY KEY");
        }
        let name = using
            .trim_start_matches("COVERING ")
            .strip_prefix("INDEX ")?;
        Some(name.split_once(" (").map_or(name, |(name, _)| name))
    });
    let problem = match index {
        Some(_) if is_search => None,
        Some(_) => Some(Problem::WholeIndex),
        // Also if it makes an automatic index, because it reads the whole table to make it.
        None => Some(Problem::NoIndex),
    };
    Some(Scan {
        table: name(table).to_owned(),
        index: index.map(str::to_owned),
        filter: None,
        problem,
    })
}

/// Before SQLite 3.36, it was `TABLE orders AS o`.
fn name(table: &str) -> &str {
    let table = table.strip_prefix("TABLE ").unwrap_or(table);
    table.split_once(" AS ").map_or(table, |(table, _)| table)
}

/// Each kind says how it is going to be read in its own way, but without conditions it is `0:`.
fn virtual_table(table: &str, how: &str) -> Option<Scan> {
    let table = name(table);
    let is_function = FUNCTIONS.contains(&table) || table.starts_with("pragma_");
    let problem = match how {
        "0:" => Problem::NoIndex,
        _ => Problem::Unknown(format!("VIRTUAL TABLE INDEX {how}")),
    };
    (!is_function).then(|| Scan {
        table: table.to_owned(),
        index: None,
        filter: None,
        problem: Some(problem),
    })
}
