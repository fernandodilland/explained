"""Writes plans.json: the plans of some queries in real databases, and how many rows each query reads.

    python collect.py postgres "psql -h ... -d ..." mysql "mysql -h ... name" sqlite sqlite3 ...

The plans are with 3 rows in each table, as in a test. Then it inserts 20,000 and counts the rows that
the query reads. There is also the plan with 20,000, but for SQLite, where it is the same. It deletes
the tables that it uses: give it an empty database.
"""

import importlib
import json
import re
import shlex
import subprocess
import sys

ROWS = 20_000
FUNCTION = open("../../src/postgres.sql", encoding="ascii").read()
TABLES = ["orders", "customers", "events", "parts"]
SCHEMA = """
create table customers (id int primary key, name varchar(50) not null, email varchar(50) not null);
create unique index customers_email on customers (email);
create table orders (id int primary key, customer int not null, state varchar(10) not null, created int not null, note varchar(50));
create index orders_customer on orders (customer);
create index orders_state on orders (state, created);
create index orders_created on orders (created);
create table events (id int primary key, kind int not null, at int not null, body varchar(50) not null);
create index events_kind on events (kind, at);
create view paid as select * from orders where state = 'paid';
"""
PARTIAL = """
create index orders_new on orders (note) where state = 'new';
create index customers_name on customers (lower(name));
"""
QUERIES = {
    "equal": "select * from orders where customer = 2",
    "key": "select * from orders where id = 2",
    "range": "select * from orders where created between 15 and 25",
    "list": "select * from orders where customer in (1, 2)",
    "two conditions": "select * from orders where customer = 2 and note = 'n2'",
    "no index": "select * from orders where note = 'n2'",
    "calculation": "select * from orders where customer + 1 = 3",
    "or, one without index": "select * from orders where customer = 2 or note = 'n2'",
    "or, both with index": "select * from orders where customer = 2 or created = 10",
    "first column": "select * from orders where state = 'paid'",
    "both columns": "select * from orders where state = 'paid' and created > 5",
    "second column": "select * from events where at = 2",
    "only the index": "select at from events where kind = 2",
    "whole index": "select kind from events",
    "second column, only the index": "select kind from events where at = 2",
    "ends with": "select * from customers where email like '%2@x'",
    "join": "select * from orders o join customers c on c.id = o.customer where o.created = 2",
    "join without index": "select * from orders o join events e on e.body = o.note where o.id = 2",
    "left join": "select * from orders o left join customers c on c.id = o.customer where o.id = 2",
    "join, all": "select * from orders o join customers c on c.id = o.customer",
    "in subquery": "select * from orders where customer in (select id from customers where email = '2@x')",
    "in subquery without index": "select * from orders where customer in (select id from customers where name = 'n2')",
    "exists": "select * from customers c where c.id = 2 and exists (select 1 from orders o where o.customer = c.id)",
    "not exists": "select * from customers c where not exists (select 1 from orders o where o.customer = c.id)",
    "subquery in select": "select id, (select count(*) from orders o where o.customer = c.id) from customers c where id = 2",
    "derived": "select * from (select customer, count(*) n from orders where created between 1 and 5 group by customer) t where n > 0",
    "derived, all": "select * from (select customer, count(*) n from orders group by customer) t where n > 90000",
    "with": "with recent as (select * from orders where created between 5 and 9) select * from recent where note = 'n2'",
    "with, twice": "with recent as (select customer, count(*) n from orders where created between 1 and 9 group by customer) select * from recent a join recent b on a.customer = b.customer + 1",
    "recursive": "with recursive t(n) as (select 1 union all select n + 1 from t where n < 5) select * from t join orders o on o.id = t.n",
    "union": "select id from orders where customer = 2 union select id from customers where email = '2@x'",
    "union without index": "select id from orders where customer = 2 union all select id from orders where note = 'n2'",
    "view": "select * from paid where created < 9000",
    "count": "select count(*) from orders",
    "count with index": "select count(*) from orders where customer = 2",
    "maximum": "select max(created) from orders",
    "maximum without index": "select max(note) from orders",
    "group": "select state, count(*) from orders group by state",
    "distinct": "select distinct customer from orders",
    "order and limit": "select * from orders order by created limit 2",
    "order by key and limit": "select * from orders order by id desc limit 2",
    "order without index and limit": "select * from orders order by note limit 2",
    "filter, order and limit": "select * from orders where note = 'n19999' order by created limit 2",
    "index, order and limit": "select * from orders where state = 'paid' order by created limit 2",
    "limit": "select * from orders limit 2",
    "order without limit": "select * from orders order by created",
    "all": "select * from orders",
    "window": "select id, row_number() over (order by created) from orders where customer = 2",
    "impossible": "select * from orders where 1 = 0",
    "no tables": "select 1",
    "update": "update orders set note = 'x' where customer = 2",
    "update without index": "update orders set note = 'x' where note = 'n2'",
    "delete": "delete from orders where id = 2",
    "delete without index": "delete from orders where note = 'n2'",
    "insert": "insert into parts select id + 50000, 1 from orders where customer = 2",
    "partition": "select * from parts where id = 2",
    "partition without index": "select * from parts where amount = 2",
}
BOTH = {
    "partial index": "select * from orders where state = 'new' and note = 'n2'",
    "whole partial index": "select * from orders where state = 'new' order by note",
    "index of an expression": "select * from customers where lower(name) = 'n2'",
}
SQLITE = BOTH | {
    "list in JSON": "select * from orders where id in (select value from json_each('[1, 2]'))",
    "values": "with v(n) as (values (1), (2)) select * from v join orders o on o.id = v.n",
    "row number": "select * from orders where rowid = 2",
    "derived with the name of the table": "select * from (select customer, count(*) n from orders group by note) orders where n > 1",
    "full text": "select * from docs where docs match 'n2'",
    "full text without a search": "select * from docs where title = 'n2'",
}
MARIADB = {
    "insert values": "insert into parts values (70000, 1)",
    "replace values": "replace into parts values (70000, 1)",
}
POSTGRES = BOTH | {
    "parameter": "select * from orders where customer = $1",
    "parameter without index": "select * from orders where note = $1",
    "tuple": "select * from orders where (state, created) > ('sent', 99990)",
    "tuple of the second column": "select * from events where (at, kind) < (2, 2)",
    "name in the text": "select * from events where at = 2 and body = 'the (kind ) of'",
    "function": "select * from generate_series(1, 3)",
    "values": "select * from (values (1), (2)) v(n) join orders o on o.id = v.n",
    "array": "select * from customers where tags @> '{2}'",
    "row number": "select * from orders where ctid = '(0,1)'",
    "for update": "select * from orders order by created limit 2 for update",
    "sample": "select * from orders tablesample system (1)",
    "soft delete": "select * from tasks where gone is null and person = 2",
    "soft delete, second column": "select * from tasks where gone is null and note = 'n2'",
    "soft delete, without index": "select * from tasks where gone is null and state = 'sent'",
    "soft delete, order and limit": "select * from tasks where gone is null and state = 'none' order by person limit 2",
    "soft delete, all": "select * from tasks where gone is null order by person",
    "queue": "select * from tasks where state = 'open' order by id limit 1 for update skip locked",
    "update of a partial index": "update tasks set note = 'x' where state = 'open'",
    "partial index in a join": "select * from tasks t join orders o on o.id = t.id where t.state = 'open' order by t.id limit 2 for update",
    "index of JSON": "select * from things where j ->> 'k' = '2'",
    "index of a cast": "select * from things where (j ->> 'k')::int = 2",
    "index of a sum": "select * from things where a + b = 4",
    "index of an element": "select * from things where tags[1] = '2'",
    "index of a sum, second column": "select * from things where b = 2",
    "index of a calculation, second column": "select * from things where lower(name) = 'n2'",
    "index of a conversion, second column": "select * from things where code::int = 2",
    "index of a column and a calculation": "select * from things where name = 'n2' and lower(name) = 'n2'",
    "index of a case": "select * from things where case when a > 5 then a else -a end = -2",
    "lateral": "select * from customers c, lateral (select * from orders o where o.customer = c.id order by created limit 1) l where c.id = 2",
}


def rows(first, last):
    """Few of them are 'paid', and each customer has at most 10."""
    for index in range(first, last + 1):
        state = "paid" if index % 200 == 2 else ("new" if index % 200 == 3 else "sent")
        yield ("orders", (index, index % 2000 if last > 9 else index, state, index * 7919 % 100_003, f"n{index}"))
        yield ("customers", (index, f"n{index}", f"{index}@x"))
        yield ("events", (index, index % 2000 if last > 9 else index, index * 7919 % 100_003, f"n{index}"))
        yield ("parts", (index, index))


def insert(first, last):
    columns = {"orders": "id, customer, state, created, note", "customers": "id, name, email", "events": "id, kind, at, body", "parts": "id, amount"}
    every = list(rows(first, last))
    for table in TABLES:
        mine = [str(row) for name, row in every if name == table]
        for start in range(0, len(mine), 1000):
            yield f"insert into {table} ({columns[table]}) values {','.join(mine[start:start + 1000])};"


class Client:
    def __init__(self, command):
        self.command = shlex.split(command)

    def run(self, sql):
        result = subprocess.run(self.command, input=sql, capture_output=True, text=True)
        if result.returncode or "ERROR" in result.stderr:
            sys.exit(f"{sql[:300]}\n{result.stderr}")
        return result.stdout


class Postgres(Client):
    def __init__(self, command):
        super().__init__(command + " -X -q -A -t -v ON_ERROR_STOP=1")
        self.name = "PostgreSQL " + self.run("show server_version").split()[0]
        # Before 16, a query with parameters has no plan without their values.
        is_old = int(self.run("show server_version_num")) < 160000
        self.queries = {name: sql for name, sql in (QUERIES | POSTGRES).items() if not (is_old and "$1" in sql)}

    def create(self):
        self.run("set client_min_messages = error; drop view if exists paid;" + "".join(f"drop table if exists {table};" for table in TABLES) + SCHEMA + PARTIAL + """
            create table parts (id int primary key, amount int not null) partition by range (id);
            create table parts_1 partition of parts for values from (0) to (10);
            create table parts_2 partition of parts for values from (10) to (1000000);
            drop table if exists tasks;
            create table tasks (id int primary key, person int not null, state varchar(10) not null, note varchar(50) not null, gone date);
            create index tasks_person on tasks (person, note) where gone is null;
            create index tasks_open on tasks (id) where state = 'open';
            drop table if exists things;
            create table things (id int primary key, a int not null, b int not null, j jsonb not null, tags text[] not null, name varchar(50) not null, code varchar(50) not null);
            create index things_json on things ((j ->> 'k'));
            create index things_cast on things (((j ->> 'k')::int));
            create index things_sum on things ((a + b), b);
            create index things_tag on things ((tags[1]));
            create index things_name on things (name, lower(name));
            create index things_code on things (code, (code::int));
            create index things_case on things ((case when a > 5 then a else -a end));
            alter table customers add tags int[];
            create index customers_tags on customers using gin (tags);""")

    def analyze(self):
        self.run("update customers set tags = array[id]")
        self.run("""insert into tasks select id, customer, case when id % 200 = 2 then 'open' else 'sent' end, note,
            case when id % 200 = 3 then date '2020-01-01' end from orders on conflict do nothing""")
        self.run("insert into things select id, id, id, json_build_object('k', id), array[id], 'n' || id, id from orders on conflict do nothing")
        for table in [*TABLES, "tasks", "things"]:
            self.run(f"vacuum analyze {table}")

    def plan(self, sql):
        return json.loads(self.run(f"{FUNCTION}; select pg_temp.explained($query${sql}$query$)"))

    def reads(self, sql):
        sql = sql.replace("$1", "'2'")

        def of(node):
            count = 0
            if "Relation Name" in node or node["Node Type"] == "Bitmap Index Scan":
                removed = sum(node.get(key, 0) for key in ("Rows Removed by Filter", "Rows Removed by Index Recheck", "Rows Removed by Join Filter"))
                count = 0 if node["Node Type"] == "ModifyTable" else (node["Actual Rows"] + removed) * node["Actual Loops"]
            if "Index Name" in node:
                # It does not count the rows of the index that it discards. A search reads 4 pages or less, and
                # each row can be in another one. The others are of the index, with 250 rows or more in each one.
                pages = node["Shared Hit Blocks"] + node["Shared Read Blocks"] - count - 4 * node["Actual Loops"]
                count += max(0, pages) * 250
            return count + sum(map(of, node.get("Plans", [])))
        return of(json.loads(self.run(f"begin; set local max_parallel_workers_per_gather = 0; explain (analyze, buffers, format json) {sql}; rollback;"))[0]["Plan"])


class MySql(Client):
    def __init__(self, command):
        super().__init__(command + " -N -r")
        version = self.run("select version()").strip()
        is_mariadb = "MariaDB" in version
        self.name = ("MariaDB " if is_mariadb else "MySQL ") + re.match(r"[\d.]+", version)[0]
        has_formats = self.run("show variables like 'explain_json_format_version'")
        self.setting = "set explain_json_format_version = 1;" if has_formats else ""
        self.queries = QUERIES | (MARIADB if is_mariadb else {})

    def create(self):
        self.run("drop view if exists paid;" + "".join(f"drop table if exists {table};" for table in TABLES) + SCHEMA + """
            create table parts (id int primary key, amount int not null) partition by range (id)
            (partition parts_1 values less than (10), partition parts_2 values less than (1000000));""")

    def analyze(self):
        self.run(f"analyze table {', '.join(TABLES)}")

    def plan(self, sql):
        return json.loads(self.run(f"{self.setting} explain format=json {sql}"))

    def reads(self, sql):
        output = self.run(f"start transaction; flush status; {sql}; select 'status'; show session status like 'Handler_read%'; rollback;")
        counts = dict(line.split("\t") for line in output.split("\nstatus\n" if "\nstatus\n" in output else "status\n")[-1].splitlines())
        return sum(int(count) for name, count in counts.items() if name not in ("Handler_read_key", "Handler_read_retry"))


class Sqlite:
    def __init__(self, module):
        library = importlib.import_module(module)
        self.connection = library.connect(":memory:", isolation_level=None)
        self.name = f"SQLite {library.sqlite_version}"
        self.queries = QUERIES | SQLITE

    def run(self, sql):
        self.connection.executescript(sql)

    def create(self):
        self.run(SCHEMA + PARTIAL + """
            create table parts (id int primary key, amount int not null);
            create virtual table docs using fts5 (title);
            create trigger docs_customers after insert on customers begin insert into docs values (new.name); end;""")

    def analyze(self):
        self.run("analyze")

    def plan(self, sql):
        return [row[3] for row in self.connection.execute(f"explain query plan {sql}")]

    def reads(self, sql):
        """There is no counter of rows. It is the steps of its virtual machine, and each row is at least 3."""
        steps = 0

        def step():
            nonlocal steps
            steps += 1

        self.connection.execute("begin")
        self.connection.set_progress_handler(step, 1)
        self.connection.execute(sql).fetchall()
        self.connection.set_progress_handler(None, 1)
        self.connection.execute("rollback")
        return steps // 3


if __name__ == "__main__":
    kinds = {"postgres": Postgres, "mysql": MySql, "sqlite": Sqlite}
    found = []
    for kind, command in zip(sys.argv[1::2], sys.argv[2::2]):
        database = kinds[kind](command)
        database.create()
        for statement in insert(1, 3):
            database.run(statement)
        if kind != "sqlite":
            database.analyze()
        plans = {name: database.plan(sql) for name, sql in database.queries.items()}
        database.run("\n".join(insert(4, ROWS)))
        database.analyze()
        for name, sql in database.queries.items():
            case = {"database": database.name, "query": name, "sql": sql, "reads": round(database.reads(sql))}
            found.append(case | {"rows": 3, "plan": plans[name]})
            if kind != "sqlite":
                found.append(case | {"rows": ROWS, "plan": database.plan(sql)})
        print(database.name, len(plans), file=sys.stderr)
    with open("plans.json", "w", encoding="ascii") as file:
        file.write("[\n" + ",\n".join(json.dumps(each, separators=(",", ":")) for each in found) + "\n]\n")
