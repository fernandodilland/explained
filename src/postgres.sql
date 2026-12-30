create or replace function pg_temp.explained(query text) returns text language plpgsql
-- With few rows, PostgreSQL reads the whole table even if there is an index. With this, it only does
-- it if there is no other way.
set enable_seqscan = off set enable_hashjoin = off set enable_mergejoin = off set enable_material = off
as $$
declare
    options text := 'format json';
    plan json;
begin
    -- So that the query can have parameters, such as $1.
    if current_setting('server_version_num')::int >= 160000 then
        options := options || ', generic_plan';
    end if;
    execute format('explain (%s) %s', options, query) into plan;
    -- What the plan does not say: the columns of each index, and which rows it has.
    return json_build_object('plan', plan, 'indexes', (
        select json_agg(json_build_object(
            'name', class.relname,
            'columns', case when method.amname = 'btree' then (
                select json_agg(pg_get_indexdef(class.oid, number, false) order by number)
                from generate_series(1, index.indnkeyatts) as number) end,
            'where', pg_get_expr(index.indpred, index.indrelid)))
        from pg_catalog.pg_index as index
        join pg_catalog.pg_class as class on class.oid = index.indexrelid
        join pg_catalog.pg_am as method on method.oid = class.relam
        where strpos(plan::text, to_json(class.relname)::text) > 0));
end $$
