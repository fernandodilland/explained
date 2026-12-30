//! The messages, the errors and the plans that are rare.

#![allow(missing_docs)]

use explained::{Error, Plan, Problem};
use proptest::prelude::*;
use std::panic::catch_unwind;

const PLAN: [&str; 3] = [
    "SEARCH orders USING INDEX orders_customer (customer=?)",
    "SCAN customers USING COVERING INDEX customers_email",
    "SCAN states",
];

/// The problem of the only table of a line.
fn sqlite(line: &str) -> Option<Problem> {
    let plan = Plan::sqlite([line]).unwrap();
    assert_eq!(plan.scans().len(), 1, "{line}");
    plan.scans()[0].problem.clone()
}

/// A plan of PostgreSQL with this node and these indexes.
fn postgres(node: &str, indexes: &str) -> Plan {
    let text = format!(r#"{{"plan": [{{"Plan": {node}}}], "indexes": {indexes}}}"#);
    Plan::postgres(&text).unwrap()
}

fn message(check: impl FnOnce() + std::panic::UnwindSafe) -> String {
    *catch_unwind(check)
        .unwrap_err()
        .downcast::<String>()
        .unwrap()
}

#[test]
fn messages() {
    let plan = Plan::sqlite(PLAN).unwrap();
    let text = "  orders: fine, with orders_customer
  customers: READS IT WHOLE, in the order of customers_email
  states: READS IT WHOLE, because no index is useful for this query";
    assert_eq!(plan.to_string(), text);
    let expected = format!("the query could read whole tables:\n{text}");
    assert_eq!(
        message(|| Plan::sqlite(PLAN).unwrap().assert_indexed()),
        expected
    );
    assert_eq!(
        message(|| Plan::sqlite(PLAN)
            .unwrap()
            .assert_indexed_except(&["states"])),
        expected
    );
    plan.assert_indexed_except(&["states", "customers"]);
    Plan::sqlite(&PLAN[..1]).unwrap().assert_indexed();
    let expected = format!("the query does not read the table state:\n{text}");
    assert_eq!(
        message(|| Plan::sqlite(PLAN)
            .unwrap()
            .assert_indexed_except(&["state", "customers"])),
        expected
    );
}

#[test]
fn messages_of_the_others() {
    let indexes = r#"[{"name": "a_b", "columns": ["a"], "where": null}]"#;
    let node = r#"{"Node Type": "Index Scan", "Relation Name": "t", "Index Name": "a_b", "Index Cond": "(b = 2)", "Filter": "(c = 3)"}"#;
    let expected = "  t: READS a_b WHOLE, because there is no condition for its first column, a\n    filter: (c = 3)";
    assert_eq!(postgres(node, indexes).to_string(), expected);
    let node = r#"{"Node Type": "Limit", "Plans": [{"Node Type": "Index Scan", "Parent Relationship": "Outer", "Relation Name": "t", "Index Name": "a_b", "Filter": "(c = 3)"}]}"#;
    let expected = "  t: COULD READ IT WHOLE, in the order of a_b, if few rows pass the filter\n    filter: (c = 3)";
    assert_eq!(postgres(node, indexes).to_string(), expected);
    assert_eq!(
        postgres(r#"{"Node Type": "Tid Scan", "Relation Name": "t"}"#, "null").to_string(),
        "  t: fine, without an index"
    );
    let node = r#"{"Node Type": "Foreign Scan", "Relation Name": "t"}"#;
    assert_eq!(
        postgres(node, "null").to_string(),
        "  t: it is not known how it is read: Foreign Scan"
    );
    let json = r#"{"query_block": {"table": {"table_name": "t", "access_type": "ALL", "rows": 3, "possible_keys": ["a"]}}}"#;
    assert_eq!(
        Plan::mysql(json).unwrap().to_string(),
        "  t: READS IT WHOLE, maybe because it has few rows: insert 1,000 to be sure"
    );
}

#[test]
fn errors() {
    let text = |result: Result<Plan, Error>| result.unwrap_err().to_string();
    assert!(text(Plan::postgres("Seq Scan on orders")).starts_with("the plan is not JSON: "));
    assert!(text(Plan::mysql("")).starts_with("the plan is not JSON: "));
    // The one of EXPLAIN (FORMAT JSON) without the function.
    let alone = text(Plan::postgres(r#"[{"Plan": {"Node Type": "Result"}}]"#));
    assert_eq!(
        alone,
        "it is not a plan: use the function pg_temp.explained, which explained::POSTGRES creates"
    );
    assert!(matches!(
        Plan::postgres(r#"{"plan": ["Utility Statement"], "indexes": null}"#),
        Err(Error::NotAPlan(_))
    ));
    assert!(
        text(Plan::mysql(
            r#"{"query": "select 1", "operation": "Rows fetched"}"#
        ))
        .contains("explain_json_format_version = 1")
    );
    // Nothing, or the lines of EXPLAIN.
    let expected = "it is not a plan: use the column detail of EXPLAIN QUERY PLAN, and if it has no rows, the query does not read a table";
    assert_eq!(text(Plan::sqlite([""; 0])), expected);
    assert_eq!(text(Plan::sqlite(["Init", "OpenRead"])), expected);
    for message in [
        "no matching row in const table",
        "Impossible WHERE noticed after reading const tables",
    ] {
        let json = format!(r#"{{"query_block": {{"table": {{"message": "{message}"}}}}}}"#);
        assert!(matches!(Plan::mysql(&json), Err(Error::NotPlanned(found)) if found == message));
    }
}

/// From SQLite 3.8 to 3.51.
#[test]
fn lines_of_sqlite() {
    for line in [
        "SEARCH TABLE orders AS o USING INDEX orders_customer (customer=?)",
        "SEARCH orders USING COVERING INDEX orders_created",
        "SEARCH orders USING INTEGER PRIMARY KEY (rowid=?)",
        "SEARCH orders USING PRIMARY KEY (id=?)",
        "SEARCH orders USING INDEX orders_customer (customer=?) LEFT-JOIN",
    ] {
        assert_eq!(sqlite(line), None, "{line}");
    }
    for line in [
        "SCAN orders",
        "SCAN TABLE orders",
        "SCAN orders LEFT-JOIN",
        "SEARCH orders",
        "SEARCH orders USING AUTOMATIC COVERING INDEX (customer=?)",
        "SEARCH orders USING AUTOMATIC PARTIAL COVERING INDEX (customer=?)",
    ] {
        assert_eq!(sqlite(line), Some(Problem::NoIndex), "{line}");
        assert_eq!(Plan::sqlite([line]).unwrap().scans()[0].table, "orders");
    }
    for line in [
        "SCAN orders USING INDEX a",
        "SCAN TABLE orders USING COVERING INDEX a",
    ] {
        assert_eq!(sqlite(line), Some(Problem::WholeIndex), "{line}");
    }
    for line in [
        "SCAN CONSTANT ROW",
        "SCAN 2 CONSTANT ROWS",
        "SCAN (subquery-1)",
        "SCAN SUBQUERY 1 AS t",
        "SCAN json_each VIRTUAL TABLE INDEX 1:",
        "SCAN TABLE json_tree AS t VIRTUAL TABLE INDEX 3:",
        "SCAN pragma_table_info VIRTUAL TABLE INDEX 1:",
    ] {
        assert_eq!(Plan::sqlite([line]).unwrap().scans(), [], "{line}");
    }
    let plan = Plan::sqlite(["SEARCH TABLE orders AS o USING INDEX a (b=?)"]).unwrap();
    assert_eq!(plan.to_string(), "  orders: fine, with a");
    let plan = Plan::sqlite(["SEARCH orders USING INTEGER PRIMARY KEY (rowid=?)"]).unwrap();
    assert_eq!(plan.to_string(), "  orders: fine, with PRIMARY KEY");
    let plan = Plan::sqlite(["SCAN orders USING INDEX a", "A NEW LINE"]).unwrap();
    assert_eq!(plan.scans().len(), 1);
    let plan = Plan::sqlite([
        "MATERIALIZE recent",
        "SEARCH orders USING INDEX a (b=?)",
        "SCAN recent",
    ])
    .unwrap();
    plan.assert_indexed();
    assert_eq!(plan.scans()[0].index.as_deref(), Some("a"));
}

/// `select * from (select customer, count(*) n from orders group by note) orders where n > 1`
#[test]
fn a_subquery_of_sqlite_with_the_name_of_a_table() {
    let lines = [
        "CO-ROUTINE orders",
        "SCAN orders",
        "USE TEMP B-TREE FOR GROUP BY",
        "SCAN orders",
    ];
    let plan = Plan::sqlite(lines).unwrap();
    assert_eq!(
        plan.to_string(),
        "  orders: READS IT WHOLE, because no index is useful for this query"
    );
    let lines = [
        "MATERIALIZE a",
        "SEARCH b USING INDEX i (c=?)",
        "MATERIALIZE d",
        "SCAN a",
        "SCAN d",
    ];
    let plan = Plan::sqlite(lines).unwrap();
    plan.assert_indexed();
    assert_eq!(plan.scans().len(), 1);

    // The one that is taken out is the last one.
    let lines = [
        "CO-ROUTINE orders",
        "SEARCH orders USING INDEX i (c=?)",
        "SCAN orders",
    ];
    Plan::sqlite(lines).unwrap().assert_indexed();

    // A recursive one reads itself once.
    let lines = [
        "MATERIALIZE t",
        "SETUP",
        "SCAN CONSTANT ROW",
        "RECURSIVE STEP",
        "SCAN t",
        "SCAN tree",
        "SCAN t",
    ];
    let plan = Plan::sqlite(lines).unwrap();
    assert_eq!(
        (plan.scans().len(), plan.scans()[0].table.as_str()),
        (1, "tree")
    );
    let lines = [
        "CO-ROUTINE t",
        "RECURSIVE STEP",
        "SCAN t",
        "SCAN t",
        "SCAN t",
    ];
    assert_eq!(Plan::sqlite(lines).unwrap().scans().len(), 1);
}

#[test]
fn virtual_tables_of_sqlite() {
    assert_eq!(
        sqlite("SCAN docs VIRTUAL TABLE INDEX 0:"),
        Some(Problem::NoIndex)
    );
    assert_eq!(
        sqlite("SCAN TABLE docs AS d VIRTUAL TABLE INDEX 0:"),
        Some(Problem::NoIndex)
    );
    let plan = Plan::sqlite(["SCAN docs VIRTUAL TABLE INDEX 0:M1"]).unwrap();
    assert_eq!(
        plan.to_string(),
        "  docs: it is not known how it is read: VIRTUAL TABLE INDEX 0:M1"
    );
    plan.assert_indexed_except(&["docs"]);
}

/// The columns are the ones that `pg_get_indexdef` returns.
#[test]
fn conditions_of_postgres() {
    let json: &[_] = &["((j ->> 'k'::text))"];
    let sum: &[_] = &["((a + b))", "b"];
    let converted: &[_] = &["code", "((code)::integer)"];
    let case: &[_] = &["(\nCASE\n    WHEN (a > 5) THEN a\n    ELSE (- a)\nEND)"];
    let row = "(ROW((state)::text, created) > ROW('sent'::text, 9))";
    for (columns, condition, is_fine) in [
        (json, "((j ->> 'k'::text) = '1'::text)", true),
        (json, "((id)::text = '1'::text)", false),
        (sum, "((a + b) = 3)", true),
        (sum, "(((a + b) = 3) AND (b = 1))", true),
        (sum, "(b = 3)", false),
        (sum, "((a + b) = (3 + c.x))", true),
        (
            &["(((j ->> 'z'::text))::integer)"],
            "(((j ->> 'z'::text))::integer = 4)",
            true,
        ),
        (&["(tags[1])"], "(tags[1] = 'zz'::text)", true),
        (&["lower(name)"], "(lower(name) = 'x'::text)", true),
        (
            &["name", "lower((name)::text)"],
            "(lower((name)::text) = 'x'::text)",
            false,
        ),
        (
            &["lower((name)::text)", "name"],
            "((name)::text = 'x'::text)",
            false,
        ),
        (converted, "((code)::integer = 2)", false),
        (converted, "((code)::text = '2'::text)", true),
        (
            converted,
            "(((code)::text = '2'::text) AND ((code)::integer = 2))",
            true,
        ),
        (case, "(CASE WHEN (a > 5) THEN a ELSE (- a) END = 2)", true),
        (&["state", "created"], row, true),
        (&["created", "state"], row, false),
        (
            &["e", "f"],
            "((f = 1) AND (e = ANY ('{1,2}'::integer[])))",
            true,
        ),
        (&["e", "f"], "(f = 'x AND (e = 1)'::text)", false),
        (&["ok", "f"], "((ok IS NOT NULL) AND (f = 1))", true),
        (&["a", "f((b AND (a > 3)))"], "f((b AND (a > 3)))", false),
        (&["o"], "((o) = 1)", false),
        (case, "(a = 1)", false),
        (&["ok"], "ok", true),
        (&["o"], "(ok = 1)", false),
        (&["o"], "((ok)::text = 'o'::text)", false),
    ] {
        let indexes =
            serde_json::json!([{"name": "i", "columns": columns, "where": null}]).to_string();
        let node = serde_json::json!({"Node Type": "Index Scan", "Relation Name": "t", "Index Name": "i", "Index Cond": condition});
        let problem = postgres(&node.to_string(), &indexes).scans()[0]
            .problem
            .clone();
        assert_eq!(problem.is_none(), is_fine, "{columns:?} {condition}");
        assert!(!format!("{problem:?}").contains("\\n"), "{problem:?}");
    }
}

#[test]
fn accesses_of_mysql() {
    let problem = |table: &str| {
        let json = format!(
            r#"{{"query_block": {{"nested_loop": [{{"table": {{"table_name": "t", {table}}}}}]}}}}"#
        );
        Plan::mysql(&json).unwrap().scans()[0].problem.clone()
    };
    for access in [
        "const",
        "eq_ref",
        "ref",
        "ref_or_null",
        "range",
        "index_merge",
        "fulltext",
        "unique_subquery",
        "index_subquery",
        "hash_range",
    ] {
        assert_eq!(
            problem(&format!(r#""access_type": "{access}""#)),
            None,
            "{access}"
        );
    }
    assert_eq!(
        problem(r#""access_type": "hash_ALL", "rows": 1000, "possible_keys": ["a"]"#),
        Some(Problem::NoIndex)
    );
    assert_eq!(
        problem(r#""access_type": "hash_index", "rows": 1000"#),
        Some(Problem::WholeIndex)
    );
    assert_eq!(
        problem(r#""access_type": "ALL", "rows": 999, "possible_keys": ["a"]"#),
        Some(Problem::FewRows)
    );
    assert_eq!(
        problem(r#""access_type": "system""#),
        Some(Problem::FewRows)
    );
    assert_eq!(
        problem(r#""access_type": "new""#),
        Some(Problem::Unknown("new".into()))
    );
    assert_eq!(
        problem(r#""rows": 3"#),
        Some(Problem::Unknown("no access type".into()))
    );
}

/// `INSERT` and `REPLACE` with values, in MariaDB and in MySQL.
#[test]
fn an_insert_does_not_read() {
    for table in [
        r#""table_name": "t""#,
        r#""insert": true, "table_name": "t", "access_type": "ALL""#,
    ] {
        let json = format!(r#"{{"query_block": {{"select_id": 1, "table": {{{table}}}}}}}"#);
        assert_eq!(Plan::mysql(&json).unwrap().scans(), [], "{table}");
    }
}

#[test]
fn rare_plans_of_postgres() {
    // There are two indexes with this name, in two schemas, and it is not known which one it is.
    let indexes = r#"[{"name": "i", "columns": ["a"], "where": null}, {"name": "i", "columns": ["b"], "where": "(c = 3)"}]"#;
    let scan = |condition: &str| {
        format!(
            r#"{{"Node Type": "Index Scan", "Relation Name": "t", "Index Name": "i", "Index Cond": "{condition}"}}"#
        )
    };
    let problem = |plan: Plan| plan.scans()[0].problem.clone();
    assert_eq!(
        problem(postgres(&scan("(a = 2)"), indexes)),
        Some(Problem::FirstColumn("b".into()))
    );
    assert_eq!(
        problem(postgres(&scan("((a = 2) AND (b = 3))"), indexes)),
        None
    );

    let whole = r#"{"Node Type": "Index Scan", "Relation Name": "t", "Index Name": "i"}"#;
    assert_eq!(problem(postgres(whole, indexes)), Some(Problem::WholeIndex));

    // A column with the name in a text, of another table, or with a name that has it.
    let indexes = r#"[{"name": "i", "columns": ["a"], "where": null}]"#;
    for condition in [
        "(b = 'it''s (a )'::text)",
        "(b = o.a)",
        "(ab = 2)",
        "((b)::text = '(a)'::text)",
        "(\\\"a b\\\" = 2)",
    ] {
        assert_eq!(
            problem(postgres(&scan(condition), indexes)),
            Some(Problem::FirstColumn("a".into())),
            "{condition}"
        );
    }
    for condition in [
        "((a)::text = 'x'::text)",
        "((b = '''(') AND (a = 1))",
        "(ROW(a, b) > ROW(1, 2))",
        "(a = ANY ('{1,2}'::integer[]))",
    ] {
        assert_eq!(
            problem(postgres(&scan(condition), indexes)),
            None,
            "{condition}"
        );
    }
    let expression =
        r#"[{"name": "i", "columns": ["COALESCE(note, 'it''s'::text)"], "where": null}]"#;
    assert_eq!(
        problem(postgres(
            &scan("(COALESCE(note, 'it''s'::text) = 'x'::text)"),
            expression
        )),
        None
    );

    // One index of the two is read whole.
    let bitmap = r#"{"Node Type": "Bitmap Heap Scan", "Relation Name": "t", "Plans": [{"Node Type": "BitmapOr", "Plans": [
        {"Node Type": "Bitmap Index Scan", "Index Name": "i", "Index Cond": "(a = 1)"},
        {"Node Type": "Bitmap Index Scan", "Index Name": "i", "Index Cond": "(b = 1)"}]}]}"#;
    let plan = postgres(bitmap, indexes);
    assert_eq!(
        (plan.scans().len(), plan.scans()[0].index.as_deref()),
        (1, Some("i, i"))
    );
    assert_eq!(problem(plan), Some(Problem::FirstColumn("a".into())));

    let plan = postgres(
        &bitmap
            .replace("(a = 1)", "(c = 1)")
            .replace("(b = 1)", "(a = 1)"),
        indexes,
    );
    assert_eq!(problem(plan), Some(Problem::FirstColumn("a".into())));

    // It can not be fine if the function did not say anything about the index.
    assert_eq!(problem(postgres(whole, "null")), Some(Problem::WholeIndex));

    // The limit is not for what is below a sort, and a join can discard rows.
    let limit = |kind: &str, filter: &str| {
        let node = format!(
            r#"{{"Node Type": "Limit", "Plans": [{{"Node Type": "{kind}", {filter} "Parent Relationship": "Outer", "Plans": [
            {{"Node Type": "Index Scan", "Parent Relationship": "Outer", "Relation Name": "t", "Index Name": "i"}}]}}]}}"#
        );
        problem(postgres(&node, indexes))
    };
    assert_eq!(limit("LockRows", ""), None);
    assert_eq!(
        limit("Subquery Scan", r#""Filter": "(a > 1)","#),
        Some(Problem::UntilEnough)
    );
    assert_eq!(limit("Nested Loop", ""), Some(Problem::UntilEnough));
    assert_eq!(limit("Unique", ""), Some(Problem::UntilEnough));
    assert_eq!(limit("Sort", ""), Some(Problem::WholeIndex));
    assert_eq!(limit("Aggregate", ""), Some(Problem::WholeIndex));
    // A node of an extension, without a table.
    let plan = postgres(r#"{"Node Type": "Custom Scan"}"#, "null");
    assert_eq!(plan.scans()[0].table, "Custom Scan");
    assert_eq!(problem(plan), Some(Problem::Unknown("Custom Scan".into())));
}

#[test]
fn a_limit_is_only_for_the_first_table() {
    let lines = ["SCAN orders USING INDEX a", "SCAN customers USING INDEX b"];
    let plan = Plan::sqlite(lines).unwrap().with_limit();
    let problems = [0, 1].map(|index| plan.scans()[index].problem.clone());
    assert_eq!(problems, [None, Some(Problem::WholeIndex)]);
    let plan = Plan::sqlite(["SCAN orders"]).unwrap().with_limit();
    assert_eq!(plan.scans()[0].problem, Some(Problem::NoIndex));

    let index = |more: &str| {
        format!(r#"{{"Node Type": "Index Scan", "Relation Name": "t", "Index Name": "i", {more}}}"#)
    };
    let limit = |node: &str| {
        let plan = postgres(
            &format!(r#"{{"Node Type": "Limit", "Plans": [{node}]}}"#),
            "[]",
        );
        plan.scans()
            .iter()
            .map(|scan| scan.problem.clone())
            .collect::<Vec<_>>()
    };
    let (outer, inner) = (
        index(r#""Parent Relationship": "Outer""#),
        index(r#""Parent Relationship": "Inner""#),
    );
    assert_eq!(limit(&outer), [None]);
    let join = format!(
        r#"{{"Node Type": "Nested Loop", "Parent Relationship": "Outer", "Plans": [{outer}, {inner}]}}"#
    );
    assert_eq!(
        limit(&join),
        [Some(Problem::UntilEnough), Some(Problem::WholeIndex)]
    );
    let join = format!(r#"{{"Node Type": "Nested Loop", "Plans": [{outer}]}}"#);
    assert_eq!(
        postgres(&join, "[]").scans()[0].problem,
        Some(Problem::WholeIndex)
    );
    let whole = r#"{"Node Type": "Seq Scan", "Relation Name": "t", "Parent Relationship": "Outer", "Filter": "(a = 1)"}"#;
    assert_eq!(limit(whole), [Some(Problem::NoIndex)]);
}

/// Without rows, it is not known if it could use an index to sort them.
#[test]
fn few_rows_that_are_sorted() {
    let table = r#""table": {"table_name": "t", "access_type": "ALL", "rows": 3}"#;
    let problem = |json: &str| {
        Plan::mysql(json).unwrap().scans()[0]
            .problem
            .clone()
            .unwrap()
    };
    assert_eq!(
        problem(&format!(r#"{{"query_block": {{{table}}}}}"#)),
        Problem::NoIndex
    );
    for sort in [
        format!(r#""filesort": {{"sort_key": "a", {table}}}"#),
        format!(
            r#""ordering_operation": {{"using_filesort": true, "nested_loop": [{{{table}}}]}}"#
        ),
    ] {
        assert_eq!(
            problem(&format!(r#"{{"query_block": {{{sort}}}}}"#)),
            Problem::FewRows
        );
    }
    for sort in [
        format!(r#""ordering_operation": {{"using_filesort": false, {table}}}"#),
        // It is not this one what is sorted.
        format!(r#""filesort": {{"subqueries": [{{"query_block": {{{table}}}}}]}}"#),
    ] {
        assert_eq!(
            problem(&format!(r#"{{"query_block": {{{sort}}}}}"#)),
            Problem::NoIndex
        );
    }
}

proptest! {
    #[test]
    fn it_never_panics(text in ".{0,60}", cond in "[ab ()'\u{e9},]{0,20}", first in "[ab('\u{e9}]{0,4}") {
        let _ = Plan::sqlite([&text, &format!("SCAN {text}"), &format!("SEARCH {text} USING {text}")]);
        let _ = Plan::postgres(&text);
        let _ = Plan::mysql(&text);
        let node = serde_json::json!({"Node Type": "Index Scan", "Index Name": "i", "Index Cond": cond, "Plans": [{"Node Type": text}]});
        let plan = serde_json::json!({"plan": [{"Plan": node}], "indexes": [{"name": "i", "columns": [first]}]});
        prop_assert!(Plan::postgres(&plan.to_string()).unwrap().to_string().len() > 5);
    }
}
