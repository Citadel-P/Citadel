UPDATE workflowruns w SET backuprunid=$5, rowversion=rowversion+1, nextcheck=clock_timestamp()
WHERE id=$1 AND actorid=$2 AND policyid=$3 AND policyversion=$4
  AND stage='Backup' AND status='Running' AND NOT cancelrequested AND backuprunid IS NULL
  AND EXISTS (SELECT FROM stacks s WHERE s.id=w.stackid AND s.rowversion=w.stackversion AND s.controlstate='Idle')
  AND EXISTS (SELECT FROM backupruns b WHERE b.id=$5 AND b.backuppolicyid=w.policyid
    AND b.triggeredbyactorid=w.actorid AND b.sourcesnapshot->>'$type'='Stack'
    AND b.sourcesnapshot->>'stackId'=w.stackid::text)
