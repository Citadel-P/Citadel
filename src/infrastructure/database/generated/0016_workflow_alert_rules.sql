-- Keep historical channel and delivery evidence. New runs select rules independently.
ALTER TABLE workflowruns
    ALTER COLUMN channelid DROP NOT NULL,
    ALTER COLUMN channelversion DROP NOT NULL,
    ADD COLUMN successruleid uuid,
    ADD COLUMN failureruleid uuid,
    ADD COLUMN cancellationruleid uuid,
    ADD COLUMN unconfirmedruleid uuid,
    ADD COLUMN alerteventid uuid,
    ADD COLUMN alertstatus text CHECK (alertstatus IN ('Pending','Created','Suppressed','Failed'));
CREATE INDEX ix_workflowruns_pending_alert ON workflowruns(nextcheck,id) WHERE alertstatus='Pending';

-- Never replay a direct send whose outcome was not recorded before upgrading.
UPDATE workflowruns SET
    status=CASE WHEN failedstep IS NOT NULL THEN 'Failed'
                WHEN stage='Delivering' THEN 'Unconfirmed'
                WHEN cancelrequested THEN 'Cancelled' ELSE 'Succeeded' END,
    delivery=CASE WHEN stage='Delivering' THEN 'Unknown' ELSE 'Skipped' END,
    reason=COALESCE(reason,CASE WHEN stage='Delivering' THEN 'Prior notification outcome unknown. Check the original destination.' ELSE 'Direct notification skipped during upgrade.' END),
    finishedat=clock_timestamp(),rowversion=rowversion+1
WHERE finishedat IS NULL AND stage IN ('Notify','Delivering');

INSERT INTO alertrules(id,createdbyactorid,limitedto,quiethours,name,type,severity,status) VALUES
('019d0000-0001-7000-8002-000000000001','00000000-0000-0000-0000-000000000001','[]','[]','Workflow Succeeded','WorkflowSucceeded','Info','Enabled'),
('019d0000-0001-7000-8002-000000000002','00000000-0000-0000-0000-000000000001','[]','[]','Workflow Failed','WorkflowFailed','Critical','Enabled'),
('019d0000-0001-7000-8002-000000000003','00000000-0000-0000-0000-000000000001','[]','[]','Workflow Cancelled','WorkflowCancelled','Info','Enabled'),
('019d0000-0001-7000-8002-000000000004','00000000-0000-0000-0000-000000000001','[]','[]','Workflow Unconfirmed','WorkflowUnconfirmed','Warning','Enabled');
