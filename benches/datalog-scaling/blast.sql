-- Blast radius as a recursive common table expression. UNION, not UNION ALL:
-- each iteration keeps only rows not already in the result, which is the
-- semi-naive delta and makes the recursion terminate.
-- Placeholders: @THREADS@, @FACTS@, @OUT@.
SET threads = @THREADS@;
CREATE TABLE depends AS SELECT * FROM read_csv('@FACTS@/depends.facts', delim = '\t', header = false, columns = {'p': 'UINTEGER', 'q': 'UINTEGER'});
CREATE TABLE vulnerable AS SELECT * FROM read_csv('@FACTS@/vulnerable.facts', delim = '\t', header = false, columns = {'p': 'UINTEGER'});
COPY (
  WITH RECURSIVE affected(p) AS (
    SELECT p FROM vulnerable
    UNION
    SELECT d.p FROM depends d JOIN affected a ON d.q = a.p
  )
  SELECT p FROM affected
) TO '@OUT@/affected.csv' (HEADER false, DELIMITER '\t');
