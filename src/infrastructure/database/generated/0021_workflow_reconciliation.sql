-- Keep pending trigger identity across changes that cannot affect execution.
CREATE OR REPLACE FUNCTION workflow_trigger_edited() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    metadata text[] := ARRAY['name','description','version','positions'];
BEGIN
    IF TG_OP='UPDATE' THEN
        IF (OLD.definition - metadata) = (NEW.definition - metadata) THEN
            UPDATE workflowpending SET revision=NEW.rowversion
            WHERE definitionid=NEW.id AND revision=OLD.rowversion;
            RETURN NEW;
        END IF;
        DELETE FROM workflowpending WHERE definitionid=NEW.id;
    END IF;
    IF NEW.definition ? 'schedule' OR OLD.definition ? 'schedule' THEN
        NEW.lastscheduledrunat := greatest(NEW.lastscheduledrunat,date_trunc('minute',clock_timestamp()));
        PERFORM pg_notify('citadel_schedules','Workflow:'||NEW.id::text);
    END IF;
    RETURN NEW;
END $$;

-- Execution uncertainty survives a later acknowledgement of remote cleanup.
ALTER TABLE scriptruns ADD COLUMN outcomeuncertain boolean NOT NULL DEFAULT false;
UPDATE scriptruns r SET outcomeuncertain=true
WHERE r.status NOT IN ('Queued','Running') AND (
    r.errormessage='Script run was interrupted by a Core restart.'
    OR EXISTS (SELECT FROM scriptexecutorreservations WHERE runid=r.id AND NOT cleanupconfirmed)
);

CREATE OR REPLACE TRIGGER workflow_script_finished AFTER UPDATE OF status ON scriptruns
    FOR EACH ROW WHEN (NOT NEW.outcomeuncertain AND NEW.trigger <> 'Workflow'
        AND OLD.status IN ('Queued','Running') AND NEW.status IN ('Succeeded','Failed'))
    EXECUTE FUNCTION workflow_script_finished();

CREATE INDEX ix_workflowruns_definition_history ON workflowruns
    (actorid, (plan->'definition'->>'id'), startedat DESC, id DESC)
    WHERE plan IS NOT NULL;
