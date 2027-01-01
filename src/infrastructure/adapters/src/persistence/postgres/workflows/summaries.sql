SELECT id, actorid, stackid, policyid, stackversion, policyversion, rowversion,
       stage, status, cancelrequested, startedat, finishedat, nodeindex, children,
       resumeat, backuprunid, operationid, releaseid, healthafter, healthyat,
       failedstep, reason, alertstatus, alerteventid, successruleid, failureruleid,
       cancellationruleid, unconfirmedruleid, ARRAY[]::text[] AS snapshots,
       CASE WHEN plan IS NOT NULL THEN jsonb_build_object(
           'definition', (plan->'definition') - 'graph' - 'positions',
           'trigger', plan->'trigger', 'revisions', '{}'::jsonb,
           'steps', ARRAY(SELECT s - 'output' FROM jsonb_array_elements(plan->'steps')
                          WITH ORDINALITY AS steps(s, i) ORDER BY i)
       ) END AS plan
