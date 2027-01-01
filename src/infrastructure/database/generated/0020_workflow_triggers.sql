-- A schedule watermark advances with the queue write. At most one occurrence
-- waits per workflow. Only the matching revision may consume its request key.
ALTER TABLE workflowdefinitions ADD COLUMN lastscheduledrunat timestamptz;
CREATE TABLE workflowpending (
    definitionid uuid PRIMARY KEY REFERENCES workflowdefinitions(id) ON DELETE CASCADE,
    revision bigint NOT NULL,
    requestid uuid NOT NULL UNIQUE DEFAULT uuidv7(),
    queuedat timestamptz NOT NULL DEFAULT clock_timestamp(),
    sourcerunid uuid,
    scheduledminute timestamptz,
    CHECK (num_nonnulls(sourcerunid,scheduledminute)=1)
);
CREATE INDEX ix_workflowpending_queue ON workflowpending(queuedat,requestid);
CREATE INDEX ix_workflowdefinitions_event ON workflowdefinitions
    ((definition->'event'->>'scriptId'), (definition->'event'->>'outcome'))
    WHERE definition ? 'event';

CREATE FUNCTION workflow_trigger_edited() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='UPDATE' THEN
        DELETE FROM workflowpending WHERE definitionid=NEW.id;
    END IF;
    IF NEW.definition ? 'schedule' OR OLD.definition ? 'schedule' THEN
        -- Saving an edit must not cause a deployment in the current minute.
        NEW.lastscheduledrunat := greatest(NEW.lastscheduledrunat,date_trunc('minute',clock_timestamp()));
        PERFORM pg_notify('citadel_schedules','Workflow:'||NEW.id::text);
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER workflow_trigger_edited BEFORE INSERT OR UPDATE OF definition ON workflowdefinitions
    FOR EACH ROW EXECUTE FUNCTION workflow_trigger_edited();
CREATE TRIGGER workflow_schedule_removed AFTER DELETE ON workflowdefinitions
    FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Workflow','key');

-- Capture terminal transitions in the Script settlement transaction, including
-- recovery. Workflow children must never recursively trigger another workflow.
CREATE FUNCTION workflow_script_finished() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO workflowpending(definitionid,revision,sourcerunid)
    SELECT d.id,d.rowversion,NEW.id FROM workflowdefinitions d
    WHERE d.definition ? 'event' AND COALESCE((d.definition->>'enabled')::boolean,true)
      AND d.definition->'event'->>'scriptId'=NEW.scriptid::text
      AND d.definition->'event'->>'outcome'=NEW.status
      AND NOT EXISTS (SELECT FROM workflowruns r WHERE r.finishedat IS NULL AND r.plan->'definition'->>'id'=d.id::text)
    -- Recheck after a concurrent edit and avoid queuing a deleted revision.
    ORDER BY d.id FOR SHARE OF d
    ON CONFLICT DO NOTHING;
    IF FOUND THEN
        PERFORM pg_notify('citadel_workflow_work','');
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER workflow_script_finished AFTER UPDATE OF status ON scriptruns
    FOR EACH ROW WHEN (NEW.trigger <> 'Workflow' AND OLD.status IN ('Queued','Running') AND NEW.status IN ('Succeeded','Failed'))
    EXECUTE FUNCTION workflow_script_finished();
