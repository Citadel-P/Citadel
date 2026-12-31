-- A channel selected before rule-based alerts has no equivalent authorized rule.
-- Keep that fact visible through subsequent backup, deployment and health transitions.
ALTER TABLE workflowruns DROP CONSTRAINT workflowruns_alertstatus_check,
    ADD CONSTRAINT workflowruns_alertstatus_check
        CHECK (alertstatus IN ('Pending','Created','Suppressed','Failed','SkippedOnUpgrade'));

UPDATE workflowruns SET alertstatus='SkippedOnUpgrade', delivery='Skipped', rowversion=rowversion+1
WHERE channelid IS NOT NULL AND delivery IS NULL AND alertstatus IS NULL
  AND stage IN ('Backup','Deploy','Health') AND status <> 'Cancelled';

-- A deleted custom rule removes its events. Retain the outcome and creation evidence.
UPDATE workflowruns w SET alerteventid=NULL
WHERE alerteventid IS NOT NULL AND NOT EXISTS (SELECT FROM alertevents e WHERE e.id=w.alerteventid);
CREATE INDEX ix_workflowruns_alertevent ON workflowruns(alerteventid) WHERE alerteventid IS NOT NULL;
ALTER TABLE workflowruns ADD CONSTRAINT fk_workflowruns_alertevent
    FOREIGN KEY (alerteventid) REFERENCES alertevents(id) ON DELETE SET NULL;
