//! The plans of PostgreSQL: <https://www.postgresql.org/docs/current/using-explain.html>.

use crate::{Error, Problem, Scan};
use serde_json::Value;

/// If the rows that a node returns stop being asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Limit {
    /// All of them are needed.
    No,
    /// Only the first ones.
    First,
    /// Only the first ones, but another node discards some of them.
    Discarding,
}

/// With fewer rows, a join can start with this table and read it whole.
const ENOUGH_ROWS: f64 = 1000.0;

/// The nodes that do not read a table by themselves, or that are read with the one above them.
const WITHOUT_TABLE: &[&str] = &[
    "Aggregate",
    "Append",
    "Bitmap Index Scan",
    "BitmapAnd",
    "BitmapOr",
    "CTE Scan",
    "Function Scan",
    "Gather",
    "Gather Merge",
    "Group",
    "Hash",
    "Hash Join",
    "Incremental Sort",
    "Limit",
    "LockRows",
    "Materialize",
    "Memoize",
    "Merge Append",
    "Merge Join",
    "ModifyTable",
    "Named Tuplestore Scan",
    "Nested Loop",
    "ProjectSet",
    "Recursive Union",
    "Result",
    "SetOp",
    "Sort",
    "Subquery Scan",
    "Table Function Scan",
    "Unique",
    "Values Scan",
    "WindowAgg",
    "WorkTable Scan",
];

pub(crate) fn read(text: &str) -> Result<Vec<Scan>, Error> {
    let value: Value = serde_json::from_str(text)?;
    let (Some(plans), Some(indexes)) = (value["plan"].as_array(), value.get("indexes")) else {
        return Err(Error::NotAPlan(
            "use the function pg_temp.explained, which explained::POSTGRES creates",
        ));
    };
    let mut reader = Reader {
        indexes: indexes.as_array().map_or(&[], Vec::as_slice),
        scans: Vec::new(),
    };
    for plan in plans {
        // A utility, such as CREATE TABLE, has no plan.
        let Some(node) = plan.get("Plan") else {
            return Err(Error::NotAPlan("the query does not read or write rows"));
        };
        reader.node(node, Limit::No, false);
    }
    Ok(reader.scans)
}

struct Reader<'a> {
    indexes: &'a [Value],
    scans: Vec<Scan>,
}

impl Reader<'_> {
    fn node(&mut self, node: &Value, limit: Limit, is_join: bool) {
        let kind = text(node, "Node Type").unwrap_or("a node without a type");
        let filter = text(node, "Filter");
        let index = text(node, "Index Name");
        match kind {
            // It reads all of them, but it can stop before.
            "Seq Scan" if limit == Limit::First && filter.is_none() => self.add(node, None, None),
            "Seq Scan" => self.add(node, None, Some(Problem::NoIndex)),
            "Index Scan" | "Index Only Scan" => {
                let mut problem = self.index(node, node, limit);
                // Without a filter, it is the number of rows that the table has.
                let has_few_rows = node["Plan Rows"]
                    .as_f64()
                    .is_some_and(|rows| rows < ENOUGH_ROWS);
                if is_join
                    && has_few_rows
                    && filter.is_none()
                    && problem == Some(Problem::WholeIndex)
                {
                    problem = Some(Problem::FewRows);
                }
                self.add(node, index, problem);
            }
            "Bitmap Heap Scan" => {
                let mut names = Vec::new();
                let mut problem = None;
                self.bitmap(node, node, &mut names, &mut problem);
                self.add(node, Some(&names.join(", ")), problem);
            }
            // With the place of the row.
            "Tid Scan" | "Tid Range Scan" => self.add(node, None, None),
            _ if !WITHOUT_TABLE.contains(&kind) => {
                self.add(node, index, Some(Problem::Unknown(kind.to_owned())));
            }
            _ => {}
        }
        for child in children(node) {
            let relationship = text(child, "Parent Relationship");
            let is_first = matches!(relationship, Some("Outer" | "Member" | "Subquery"));
            let limit = match kind {
                _ if !is_first => Limit::No,
                "Limit" => Limit::First,
                "Append" | "LockRows" | "Merge Append" | "ProjectSet" | "Result"
                | "Subquery Scan" | "Gather" | "Gather Merge" => match filter {
                    Some(_) if limit == Limit::First => Limit::Discarding,
                    _ => limit,
                },
                // Some rows can have nothing to join with.
                "Nested Loop" | "Unique" if limit != Limit::No => Limit::Discarding,
                _ => Limit::No,
            };
            self.node(child, limit, kind == "Nested Loop");
        }
    }

    /// The indexes of the bitmap of a table, which are its children.
    fn bitmap<'a>(
        &self,
        table: &Value,
        node: &'a Value,
        names: &mut Vec<&'a str>,
        problem: &mut Option<Problem>,
    ) {
        for child in children(node) {
            if text(child, "Node Type") == Some("Bitmap Index Scan") {
                names.extend(text(child, "Index Name"));
                let found = self.index(table, child, Limit::No);
                *problem = problem.take().or(found);
            }
            self.bitmap(table, child, names, problem);
        }
    }

    /// If an index is really used to find the rows of a table.
    fn index(&self, table: &Value, node: &Value, limit: Limit) -> Option<Problem> {
        // The name can be in two schemas, and the plan does not say which one is.
        let index = || {
            let name = text(node, "Index Name");
            self.indexes
                .iter()
                .filter(move |index| text(index, "name") == name)
        };
        if let Some(condition) = text(node, "Index Cond") {
            return index().find_map(|index| {
                let columns = index["columns"]
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_str);
                let columns: Vec<&str> = columns.map(without_parentheses).collect();
                (!has_first(condition, &columns))
                    .then(|| Problem::FirstColumn(words(columns.first().unwrap_or(&""))))
            });
        }
        let is_partial = index().count() > 0 && index().all(|index| index["where"].is_string());
        // The rows of a partial index have its condition. The plan repeats it if it locks them.
        let discards = text(table, "Filter")
            .is_some_and(|filter| index().all(|index| text(index, "where") != Some(filter)));
        match limit {
            // It needs all the rows of the index, and they are only some of the table.
            _ if is_partial && !discards => None,
            Limit::First if !discards => None,
            Limit::No => Some(Problem::WholeIndex),
            Limit::First | Limit::Discarding => Some(Problem::UntilEnough),
        }
    }

    fn add(&mut self, node: &Value, index: Option<&str>, problem: Option<Problem>) {
        let table = text(node, "Relation Name").or(text(node, "Node Type"));
        self.scans.push(Scan {
            table: table.unwrap_or_default().to_owned(),
            index: index.map(str::to_owned),
            filter: text(node, "Filter").map(str::to_owned),
            problem,
        });
    }
}

fn text<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node.get(key).and_then(Value::as_str)
}

fn children(node: &Value) -> &[Value] {
    node["Plans"].as_array().map_or(&[], Vec::as_slice)
}

/// If the condition of an index, such as `((state = 'paid'::text) AND (created > 5))`, has one for its
/// first column. The others do not help to find where it starts.
fn has_first(condition: &str, columns: &[&str]) -> bool {
    let columns: Vec<String> = columns.iter().map(|column| simplify(column)).collect();
    let condition = simplify(condition);
    let parts = split(without_parentheses(&condition), " AND ");
    let is_one = parts.len() == 1;
    parts.into_iter().any(|part| {
        let part = if is_one {
            part
        } else {
            without_parentheses(part)
        };
        // `(a, b) > (1, 2)` is only useful for `a`.
        let part = part
            .strip_prefix("ROW(")
            .map_or(part, |row| split(row, ",")[0]);
        // There can be an index of `a` and `a::integer`.
        let longest = columns
            .iter()
            .enumerate()
            .filter(|(_, column)| starts_with(part, column))
            .min_by_key(|(_, column)| std::cmp::Reverse(column.len()));
        longest.is_some_and(|(index, _)| index == 0)
    })
}

/// If a condition is for this column, which is always at its left. It can be converted to another type:
/// `(state)::text = 'paid'::text`.
fn starts_with(condition: &str, column: &str) -> bool {
    let converted = condition
        .strip_prefix('(')
        .and_then(|rest| rest.strip_prefix(column));
    match condition.strip_prefix(column) {
        Some(rest) => rest.is_empty() || rest.starts_with(' '),
        None => converted.is_some_and(|rest| rest.starts_with(")::")),
    }
}

/// Without the texts, which could have anything, and with one space between the words. A quote inside
/// of a text is written twice.
fn simplify(sql: &str) -> String {
    words(&sql.split('\'').step_by(2).collect::<Vec<_>>().join("''"))
}

fn words(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Splits it, but not inside of parentheses.
fn split<'a>(sql: &'a str, separator: &str) -> Vec<&'a str> {
    let (mut parts, mut start, mut depth) = (Vec::new(), 0, 0);
    for (index, letter) in sql.char_indices() {
        match letter {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 && sql[index..].starts_with(separator) {
            parts.push(&sql[start..index]);
            start = index + separator.len();
        }
    }
    parts.push(&sql[start..]);
    parts
}

/// PostgreSQL writes one more pair in a condition, and in an expression that is not a function:
/// `((a + b))`.
fn without_parentheses(sql: &str) -> &str {
    let inside = sql.strip_prefix('(').and_then(|sql| sql.strip_suffix(')'));
    inside.unwrap_or(sql)
}
