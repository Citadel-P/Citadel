UPDATE workflowruns w SET operationid=$5, rowversion=w.rowversion+1, nextcheck=clock_timestamp()
FROM backupruns b JOIN backuppolicies p ON p.id=b.backuppolicyid
WHERE w.id=$1 AND w.actorid=$2 AND w.stackid=$3 AND w.stackversion=$4
  AND w.stage='Deploy' AND w.status='Running' AND NOT w.cancelrequested AND w.operationid IS NULL
  AND w.backuprunid=b.id AND b.triggeredbyactorid=w.actorid AND w.policyid=p.id
  AND p.enabled AND p.archivedat IS NULL AND p.controlstate='Idle' AND b.sourcesnapshot=p.source
  AND b.backuprepositoryid=p.backuprepositoryid AND b.status='Succeeded'
  AND b.errorcode IS NULL AND b.errormessage IS NULL AND COALESCE(b.exitcode,0)=0
  AND b.completedat IS NOT NULL AND b.snapshotavailability='Available' AND b.warnings='[]'::jsonb
  AND NOT EXISTS (SELECT FROM backuprepositoryleases l JOIN backupruns active ON active.id=l.ownerrunid
    WHERE l.backuprepositoryid=b.backuprepositoryid AND l.operationtype='Backup'
      AND active.backuppolicyid=b.backuppolicyid)
  AND cardinality(w.snapshots)>0
  AND NOT EXISTS (SELECT FROM backuprunitems i WHERE i.backuprunid=b.id AND
    (i.completedat IS NULL OR i.errorcode IS NOT NULL OR i.errormessage IS NOT NULL OR COALESCE(i.exitcode,0)<>0
     OR i.status<>'Succeeded' OR i.resticsnapshotid IS NULL OR i.resticsnapshotid=''))
  AND w.snapshots=ARRAY(SELECT i.resticsnapshotid FROM backuprunitems i WHERE i.backuprunid=b.id ORDER BY i.resticsnapshotid COLLATE "C")
