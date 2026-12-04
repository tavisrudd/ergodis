-- Every package's transitive dependencies as a recursive common table
-- expression with UNION semantics. Placeholders: @THREADS@, @FACTS@, @OUT@.
SET threads = @THREADS@;
CREATE TABLE depends AS SELECT * FROM read_csv('@FACTS@/depends.facts', delim = '\t', header = false, columns = {'p': 'UINTEGER', 'q': 'UINTEGER'});
COPY (
  WITH RECURSIVE reaches(p, q) AS (
    SELECT p, q FROM depends
    UNION
    SELECT d.p, r.q FROM depends d JOIN reaches r ON d.q = r.p
  )
  SELECT p, q FROM reaches
) TO '@OUT@/reaches.csv' (HEADER false, DELIMITER '\t');
