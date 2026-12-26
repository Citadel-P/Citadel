-- The built-in Viewer role adds event visibility only for readable owners.
-- Use the immutable seed ID and include enabled team memberships.
, alert_viewer AS (
    SELECT 1 FROM actor_scope s JOIN actorroles ar USING(actorid)
    WHERE ar.roleid='30000000-0000-0000-0000-000000000003'
)
