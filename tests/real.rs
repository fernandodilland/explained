//! The plans of real databases, compared with the rows that each query read there. `plans/collect.py`
//! wrote them.

#![allow(missing_docs)]

use explained::{Plan, Problem};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Case {
    database: String,
    query: String,
    /// With 20,000 rows in each table.
    reads: u32,
    /// How many there were when it made the plan.
    rows: u32,
    plan: Value,
}

impl Case {
    fn is(&self, database: &str) -> bool {
        self.database.starts_with(database)
    }

    fn plan(&self) -> Plan {
        let plan = if self.is("PostgreSQL") {
            Plan::postgres(&self.plan.to_string())
        } else if self.is("SQLite") {
            Plan::sqlite(
                self.plan
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|line| line.as_str().unwrap()),
            )
        } else {
            Plan::mysql(&self.plan.to_string())
        };
        plan.unwrap_or_else(|error| panic!("{} {}: {error}", self.database, self.query))
    }

    fn name(&self) -> String {
        format!(
            "{}, {} rows, {}: it reads {}\n{}",
            self.database,
            self.rows,
            self.query,
            self.reads,
            self.plan()
        )
    }
}

fn cases() -> Vec<Case> {
    serde_json::from_str(include_str!("plans/plans.json")).unwrap()
}

fn is_fine(plan: &Plan) -> bool {
    plan.scans().iter().all(|scan| scan.problem.is_none())
}

/// The ones that are fine, but it can not know it. They are in the README.
fn is_false_alarm(case: &Case) -> bool {
    let has_limit =
        ["limit", "order and limit", "order by key and limit"].contains(&case.query.as_str());
    match case.query.as_str() {
        _ if has_limit => !case.is("PostgreSQL"),
        "sample" => true,
        // The order of the joins is other one with few rows.
        "recursive" => case.rows == 3 && !case.is("SQLite"),
        "distinct" => case.rows == 3 && case.is("MySQL"),
        // It counts the rows without steps. A condition that is never true, an alias, and a virtual
        // table.
        "count" | "impossible" | "with, twice" | "full text" => case.is("SQLite"),
        _ => false,
    }
}

#[test]
fn as_many_rows_as_it_reads() {
    let cases = cases();
    for case in &cases {
        // Nothing is between 1,000 and 13,000.
        assert!(!(1000..13_000).contains(&case.reads), "{}", case.name());
        // It can not know that the condition of the index is true in almost all the rows.
        let reads_few = case.reads < 1000 || case.query == "soft delete, all";
        assert_eq!(
            is_fine(&case.plan()),
            reads_few && !is_false_alarm(case),
            "{}",
            case.name()
        );
    }
    // The numbers of the README.
    let alarms = cases.iter().filter(|case| is_false_alarm(case)).count();
    assert_eq!((cases.len(), alarms), (1244, 60));
}

/// If the tables are large, the answer is sure.
#[test]
fn few_rows() {
    let mut count = 0;
    for case in cases() {
        let has_few = case
            .plan()
            .scans()
            .iter()
            .any(|scan| scan.problem == Some(Problem::FewRows));
        assert!(!has_few || case.rows == 3, "{}", case.name());
        count += u32::from(has_few);
    }
    assert!(count > 20, "{count}");
}

#[test]
fn with_limit() {
    let mut count = 0;
    for case in cases()
        .iter()
        .filter(|case| case.rows > 3 || case.is("SQLite"))
    {
        let plan = case.plan().with_limit();
        match case.query.as_str() {
            "order and limit" | "order by key and limit" => {
                plan.assert_indexed();
                count += 1;
            }
            "filter, order and limit" | "order without index and limit" | "no index" => {
                assert!(!is_fine(&plan), "{}", case.name());
            }
            _ => {}
        }
    }
    assert!(count >= 14, "{count}");
}

#[test]
fn problems() {
    let mut count = 0;
    for case in cases() {
        let plan = case.plan();
        let problem = plan.scans().iter().find_map(|scan| scan.problem.clone());
        let is_postgres = case.is("PostgreSQL");
        let expected = match case.query.as_str() {
            "no index"
            | "calculation"
            | "ends with"
            | "full text without a search"
            | "derived with the name of the table" => Problem::NoIndex,
            "soft delete, second column" => Problem::FirstColumn("person".into()),
            "soft delete, order and limit" if case.rows == 3 => Problem::UntilEnough,
            "second column"
            | "second column, only the index"
            | "tuple of the second column"
            | "name in the text"
                if is_postgres =>
            {
                Problem::FirstColumn("kind".into())
            }
            "index of a sum, second column" => Problem::FirstColumn("(a + b)".into()),
            "index of a calculation, second column" => Problem::FirstColumn("name".into()),
            "index of a conversion, second column" => Problem::FirstColumn("code".into()),
            "full text" => Problem::Unknown("VIRTUAL TABLE INDEX 0:M1".into()),
            "filter, order and limit" if is_postgres => Problem::UntilEnough,
            "whole index" | "count" | "soft delete, without index" => Problem::WholeIndex,
            "recursive" if is_postgres && case.rows == 3 => Problem::FewRows,
            "sample" => Problem::Unknown("Sample Scan".into()),
            "or, one without index" if case.rows == 3 && !is_postgres && !case.is("SQLite") => {
                Problem::FewRows
            }
            _ => continue,
        };
        assert_eq!(problem, Some(expected), "{}", case.name());
        count += 1;
    }
    assert!(count > 80, "{count}");
}

/// The table and the index are the right ones, also in a join.
#[test]
fn names() {
    for case in cases() {
        let plan = case.plan();
        let find = |tables: [&str; 2]| {
            plan.scans()
                .iter()
                .find(|scan| tables.contains(&scan.table.as_str()))
                .unwrap()
        };
        match case.query.as_str() {
            "equal" | "update" | "insert" | "window" => assert_eq!(
                find(["orders", "o"]).index.as_deref(),
                Some("orders_customer")
            ),
            "join" => {
                assert_eq!(
                    find(["orders", "o"]).index.as_deref(),
                    Some("orders_created")
                );
                let index = find(["customers", "c"]).index.clone().unwrap();
                assert!(
                    ["customers_pkey", "PRIMARY", "sqlite_autoindex_customers_1"]
                        .contains(&index.as_str())
                );
            }
            "no index" => assert!(find(["orders", "o"]).index.is_none()),
            "impossible" if !case.is("SQLite") => assert_eq!(plan.scans(), []),
            _ => {}
        }
    }
}

/// Without the condition of the index, it can not be fine.
#[test]
fn without_the_condition() {
    let mut count = 0;
    for case in cases()
        .iter()
        .filter(|case| case.is("PostgreSQL") && is_fine(&case.plan()))
    {
        let text = case.plan.to_string();
        let without = Plan::postgres(&text.replace("\"Index Cond\"", "\"Other\"")).unwrap();
        // They have a limit, or an index with only the rows that they need.
        let is_other = [
            "maximum",
            "partial index",
            "index, order and limit",
            "soft delete",
        ]
        .contains(&case.query.as_str());
        if text.contains("Index Cond") && !is_other {
            assert!(!is_fine(&without), "{}", case.name());
            count += 1;
        }
    }
    assert!(count > 80, "{count}");
}
