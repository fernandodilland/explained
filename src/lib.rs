//! Checks in a test that a SQL query uses an index, from what `EXPLAIN` says.
//!
//! Without an index, a query is fast in the tests, which have three rows, and slow in production,
//! which has three million. This crate reads the plan of the database, and it does not connect to it:
//! run `EXPLAIN` with the library that you use.
//!
//! ```
//! use explained::Plan;
//!
//! // What EXPLAIN QUERY PLAN returns in SQLite.
//! let plan = Plan::sqlite(["SEARCH orders USING INDEX orders_customer (customer=?)"])?;
//! plan.assert_indexed();
//!
//! let plan = Plan::sqlite(["SCAN orders"])?;
//! assert_eq!(
//!     plan.to_string(),
//!     "  orders: READS IT WHOLE, because no index is useful for this query"
//! );
//! # Ok::<(), explained::Error>(())
//! ```
//!
//! # PostgreSQL
//!
//! Create the function of [`POSTGRES`] once in each connection, and give the query to it:
//!
//! ```ignore
//! sqlx::query(explained::POSTGRES).execute(&mut db).await?;
//!
//! let plan: String = sqlx::query_scalar("SELECT pg_temp.explained($1)")
//!     .bind("SELECT * FROM orders WHERE customer = $1")
//!     .fetch_one(&mut db)
//!     .await?;
//! Plan::postgres(&plan)?.assert_indexed();
//! ```
//!
//! With few rows, PostgreSQL reads the whole table even if there is an index. The function turns that
//! off, only for its own `EXPLAIN`. It also returns the first column of each index, which is not in
//! the plan: an index of `(kind, at)` is read whole to look for an `at`.
//!
//! Before PostgreSQL 16, write the values in the query, and not `$1`.
//!
//! # MySQL and MariaDB
//!
//! Give the result of `EXPLAIN FORMAT=JSON` to [`Plan::mysql`]. In MySQL 8.3 or later, run
//! `SET explain_json_format_version = 1` first. If the tables have few rows, it can be
//! [`Problem::FewRows`]: with 1,000, it is not.

mod mysql;
mod postgres;
mod sqlite;

use std::fmt;

/// The SQL that creates the function `pg_temp.explained`, which returns what
/// [`Plan::postgres`] needs. It is temporary: each connection has its own, and it goes away with it.
pub const POSTGRES: &str = include_str!("postgres.sql");

/// How a database is going to read each table of a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    scans: Vec<Scan>,
}

/// How a table is read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Scan {
    /// The name of the table. In SQLite, it is its alias if it has one, and in MySQL and MariaDB
    /// too.
    pub table: String,
    /// The index that is used, or some of them.
    pub index: Option<String>,
    /// The condition that is checked after each row is read, if the plan says it.
    pub filter: Option<String>,
    /// Why it could read more than it needs. `None` if it is fine.
    pub problem: Option<Problem>,
}

/// Why a table could be read more than it needs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Problem {
    /// It reads the whole table: no index is useful.
    NoIndex,
    /// It reads a whole index, from the start to the end. In SQLite, MySQL and MariaDB, the plan
    /// does not say if there is a `LIMIT`: see [`Plan::with_limit`].
    WholeIndex,
    /// It reads a whole index, because there is no condition for its first column, which is this
    /// one. The database looks for the others one by one.
    FirstColumn(String),
    /// It reads the rows in the order of an index until there are enough for the `LIMIT`, but it
    /// discards some of them. If few are right, it reads almost all of them.
    UntilEnough,
    /// It reads the whole table, but maybe because it has very few rows. With 1,000 or more, the plan
    /// is that of a large table. It is for MySQL and MariaDB and, in PostgreSQL, for the joins.
    FewRows,
    /// The plan has something that this version does not know, which is this.
    Unknown(String),
}

/// The text is not a plan that can be checked.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// It is not JSON.
    Json(serde_json::Error),
    /// It is something else, or a part is missing.
    NotAPlan(&'static str),
    /// MySQL and MariaDB look for the rows with a key before they make the plan. There was none, and
    /// they did not finish it. Insert the rows that the query looks for.
    NotPlanned(String),
}

impl Plan {
    /// Reads what the function of [`POSTGRES`] returns.
    ///
    /// # Errors
    ///
    /// If it is something else.
    pub fn postgres(text: &str) -> Result<Self, Error> {
        postgres::read(text).map(|scans| Self { scans })
    }

    /// Reads what `EXPLAIN FORMAT=JSON` returns in MySQL and MariaDB.
    ///
    /// # Errors
    ///
    /// If it is something else, or if the database did not make the plan because some row does not
    /// exist.
    pub fn mysql(json: &str) -> Result<Self, Error> {
        mysql::read(json).map(|scans| Self { scans })
    }

    /// Reads the column `detail`, which is the last one, of the rows that `EXPLAIN QUERY PLAN`
    /// returns in SQLite.
    ///
    /// # Errors
    ///
    /// If they are something else.
    pub fn sqlite(details: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Self, Error> {
        sqlite::read(details).map(|scans| Self { scans })
    }

    /// The query has a `LIMIT`, and it reads few rows until it has enough. The plans of SQLite, MySQL
    /// and MariaDB do not say it, and reading the first table in the order of an index is then fine.
    ///
    /// In SQLite, the plan does not say either if there is a condition that discards rows. Do not use
    /// this if there is one.
    #[must_use]
    pub fn with_limit(mut self) -> Self {
        if let Some(first) = self.scans.first_mut()
            && first.problem == Some(Problem::WholeIndex)
        {
            first.problem = first.filter.as_ref().map(|_| Problem::UntilEnough);
        }
        self
    }

    /// Each time that a table is read, in the order of the plan. If the query uses it twice, it is
    /// twice.
    #[must_use]
    pub fn scans(&self) -> &[Scan] {
        &self.scans
    }

    /// Checks that an index is used to read each table.
    ///
    /// # Panics
    ///
    /// If some table has a [`Problem`]. The message has all of them.
    #[track_caller]
    pub fn assert_indexed(&self) {
        self.assert_indexed_except(&[]);
    }

    /// The same as [`assert_indexed`](Self::assert_indexed), but these tables can be read in any way:
    /// for example, because they are always small.
    ///
    /// # Panics
    ///
    /// If some other table has a [`Problem`], or if the query does not use one of these.
    #[track_caller]
    pub fn assert_indexed_except(&self, tables: &[&str]) {
        for table in tables {
            assert!(
                self.scans.iter().any(|scan| scan.table == *table),
                "the query does not read the table {table}:\n{self}"
            );
        }
        let is_fine = |scan: &Scan| scan.problem.is_none() || tables.contains(&scan.table.as_str());
        assert!(
            self.scans.iter().all(is_fine),
            "the query could read whole tables:\n{self}"
        );
    }
}

/// One line for each table, and one more for its condition if it has a problem.
impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, scan) in self.scans.iter().enumerate() {
            let line = if index == 0 { "" } else { "\n" };
            write!(f, "{line}{scan}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Scan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  {}: ", self.table)?;
        let index = self.index.as_deref().unwrap_or("an index");
        match &self.problem {
            None if self.index.is_none() => f.write_str("fine, without an index"),
            None => write!(f, "fine, with {index}"),
            Some(Problem::NoIndex) => {
                f.write_str("READS IT WHOLE, because no index is useful for this query")
            }
            Some(Problem::WholeIndex) => write!(f, "READS IT WHOLE, in the order of {index}"),
            Some(Problem::FirstColumn(column)) => write!(
                f,
                "READS {index} WHOLE, because there is no condition for its first column, {column}"
            ),
            Some(Problem::UntilEnough) => write!(
                f,
                "COULD READ IT WHOLE, in the order of {index}, if few rows pass the filter"
            ),
            Some(Problem::FewRows) => f.write_str(
                "READS IT WHOLE, maybe because it has few rows: insert 1,000 to be sure",
            ),
            Some(Problem::Unknown(what)) => {
                write!(f, "it is not known how it is read: {what}")
            }
        }?;
        match (&self.problem, &self.filter) {
            (Some(_), Some(filter)) => write!(f, "\n    filter: {filter}"),
            _ => Ok(()),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(error) => write!(f, "the plan is not JSON: {error}"),
            Self::NotAPlan(why) => write!(f, "it is not a plan: {why}"),
            Self::NotPlanned(message) => write!(
                f,
                "the database did not make the plan, insert the rows that the query looks for: {message}"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error) => Some(error),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}
