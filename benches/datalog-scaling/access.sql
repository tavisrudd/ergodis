-- Access audit over nested groups: membership closed under nesting as a
-- recursive common table expression with UNION semantics, then the
-- non-recursive access rules with duplicates removed.
-- Placeholders: @THREADS@, @FACTS@, @OUT@.
SET threads = @THREADS@;
CREATE TABLE in_group AS SELECT * FROM read_csv('@FACTS@/in_group.facts', delim = '\t', header = false, columns = {'u': 'UINTEGER', 'g': 'UINTEGER'});
CREATE TABLE subgroup AS SELECT * FROM read_csv('@FACTS@/subgroup.facts', delim = '\t', header = false, columns = {'h': 'UINTEGER', 'g': 'UINTEGER'});
CREATE TABLE role_of AS SELECT * FROM read_csv('@FACTS@/role_of.facts', delim = '\t', header = false, columns = {'g': 'UINTEGER', 'r': 'UINTEGER'});
CREATE TABLE user_role AS SELECT * FROM read_csv('@FACTS@/user_role.facts', delim = '\t', header = false, columns = {'u': 'UINTEGER', 'r': 'UINTEGER'});
CREATE TABLE grants AS SELECT * FROM read_csv('@FACTS@/grants.facts', delim = '\t', header = false, columns = {'r': 'UINTEGER', 'x': 'UINTEGER'});
COPY (
  WITH RECURSIVE member(u, g) AS (
    SELECT u, g FROM in_group
    UNION
    SELECT m.u, s.g FROM member m JOIN subgroup s ON m.g = s.h
  )
  SELECT m.u, gr.x FROM member m JOIN role_of ro ON m.g = ro.g JOIN grants gr ON ro.r = gr.r
  UNION
  SELECT ur.u, gr.x FROM user_role ur JOIN grants gr ON ur.r = gr.r
) TO '@OUT@/can_access.csv' (HEADER false, DELIMITER '\t');
