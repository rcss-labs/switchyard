-- What every PostgreSQL of scripts/databases-real.sh holds before the first check. The logins'
-- passwords are made for the run and set by the script.
CREATE DATABASE shop;
\connect shop

CREATE TABLE orders (id int PRIMARY KEY, state text NOT NULL, email text);
INSERT INTO orders
  SELECT n, CASE WHEN n % 10 = 0 THEN 'stuck' ELSE 'done' END, 'person' || n || '@example.invalid'
  FROM generate_series(1, 10000) AS n;
CREATE SEQUENCE order_numbers;

-- Run with its owner's rights, by whoever may call it.
CREATE FUNCTION add_order() RETURNS void LANGUAGE sql SECURITY DEFINER
  AS 'INSERT INTO orders VALUES (nextval(''order_numbers'') + 100000, ''new'', NULL)';
CREATE PROCEDURE add_order_and_commit() LANGUAGE plpgsql AS
  'BEGIN COMMIT; INSERT INTO orders VALUES (200000, ''new'', NULL); END';

-- A login that can only read, one that may write, and one that reaches the writing only by
-- SET ROLE.
CREATE ROLE reader LOGIN;
GRANT pg_read_all_data TO reader;
CREATE ROLE writer LOGIN;
GRANT SELECT, INSERT, UPDATE, DELETE, TRUNCATE ON orders TO writer;
GRANT USAGE, UPDATE ON SEQUENCE order_numbers TO writer;
GRANT CREATE ON SCHEMA public TO writer;
CREATE ROLE sleeper LOGIN NOINHERIT;
GRANT writer TO sleeper;
