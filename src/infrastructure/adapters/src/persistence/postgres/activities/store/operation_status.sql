CASE WHEN o.status <> 'Running' THEN o.status
         WHEN o.kind='Pull' AND clock_timestamp() < o.startedat + interval '10 minutes' THEN 'Running'
         WHEN o.kind='Deployment' AND d.controlstate='Processing' AND d.rowversion=o.claimversion THEN 'Running'
         WHEN o.kind IN ('Stack','Rollback') AND st.controlstate='Processing' AND st.rowversion=o.claimversion THEN 'Running'
         ELSE 'Unconfirmed' END
