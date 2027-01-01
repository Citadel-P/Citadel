-- A protected Stack sequence still requires its backup evidence. Independent
-- state operations use their own targets and cannot satisfy an Apply guard.
ALTER TABLE workflowruns DROP CONSTRAINT workflowruns_stage_check,
    ADD CONSTRAINT workflowruns_stage_check CHECK (stage IN ('Backup','Deploy','Health','Notify','Delivering','Delay','Script','Deployment','StackAction')),
    DROP CONSTRAINT workflowruns_targets_check,
    ADD CONSTRAINT workflowruns_targets_check CHECK (
        (stackid IS NOT NULL AND policyid IS NOT NULL)
        OR (stackid IS NULL AND policyid IS NULL AND plan IS NOT NULL
            AND stackversion=0 AND policyversion=0
            AND stage IN ('Script','Deployment','Delay','StackAction'))
    );

-- Exact reverse lookup for native completions. A state mutation has no native
-- run table, so its completion receipt lives with its workflow claim.
CREATE TABLE workflowstepclaims (
    runid uuid NOT NULL REFERENCES workflowruns(id) ON DELETE CASCADE,
    nodeindex integer NOT NULL CHECK (nodeindex BETWEEN 0 AND 31),
    kind text NOT NULL,
    operationid text NOT NULL,
    targetid uuid NOT NULL,
    revision bigint NOT NULL,
    outcome text CHECK (outcome IN ('Succeeded','Failed','Unconfirmed')),
    finishedat timestamptz,
    PRIMARY KEY (runid,nodeindex),
    UNIQUE (kind,operationid),
    CHECK ((outcome IS NULL) = (finishedat IS NULL))
);
INSERT INTO workflowstepclaims(runid,nodeindex,kind,operationid,targetid,revision)
SELECT w.id,child.key::int,node->>'kind',child.value,
       (node->>(lower(node->>'kind')||'Id'))::uuid,
       (w.plan->'revisions'->>child.key)::bigint
FROM workflowruns w CROSS JOIN LATERAL jsonb_each_text(w.children) child
CROSS JOIN LATERAL (SELECT w.plan->'definition'->'nodes'->(child.key::int) AS node) n
WHERE node->>'kind' IN ('Script','Deployment');

-- A definition can change or be deleted while its earlier runs remain visible.
-- Each owner has its own references. A target going away must not erase the
-- evidence used for authorization, so only the owning row has a foreign key.
CREATE TABLE workflowdefinitionreferences (
    definitionid uuid NOT NULL REFERENCES workflowdefinitions(id) ON DELETE CASCADE,
    resourcetype integer NOT NULL,
    resourceid uuid NOT NULL,
    PRIMARY KEY (definitionid, resourcetype, resourceid)
);
CREATE TABLE workflowrunreferences (
    runid uuid NOT NULL REFERENCES workflowruns(id) ON DELETE CASCADE,
    resourcetype integer NOT NULL,
    resourceid uuid NOT NULL,
    activestack boolean NOT NULL CHECK (NOT activestack OR resourcetype=2),
    PRIMARY KEY (runid, resourcetype, resourceid)
);

-- ResourceType IDs are the same ones stored by resourceaccesses and permissions.
-- Repeated steps and a Script used as both trigger and action need one grant.
CREATE FUNCTION workflow_resource_references(doc jsonb, stack_id uuid, policy_id uuid)
RETURNS TABLE(resourcetype integer, resourceid uuid)
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT DISTINCT kind, id
    FROM (
        VALUES (2, stack_id), (16, policy_id), (13, (doc->'event'->>'scriptId')::uuid)
        UNION ALL
        SELECT CASE node->>'kind' WHEN 'Deployment' THEN 1 WHEN 'StackAction' THEN 2 WHEN 'Script' THEN 13 END,
               CASE node->>'kind' WHEN 'Deployment' THEN (node->>'deploymentId')::uuid
                                  WHEN 'StackAction' THEN (node->>'stackId')::uuid
                                  WHEN 'Script' THEN (node->>'scriptId')::uuid END
        FROM jsonb_array_elements(doc->'nodes') node
    ) refs(kind, id)
    WHERE id IS NOT NULL
$$;

CREATE FUNCTION record_workflow_definition_references() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='UPDATE' THEN
        DELETE FROM workflowdefinitionreferences WHERE definitionid=NEW.id;
    END IF;
    IF NOT (NEW.definition ? 'deleted') THEN
        INSERT INTO workflowdefinitionreferences
        SELECT NEW.id, ref.* FROM workflow_resource_references(NEW.definition,
            (NEW.definition->'targets'->>'stack')::uuid, (NEW.definition->'targets'->>'policy')::uuid) ref;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER workflow_definition_references AFTER INSERT OR UPDATE OF definition ON workflowdefinitions
    FOR EACH ROW EXECUTE FUNCTION record_workflow_definition_references();

CREATE FUNCTION record_workflow_run_references() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='UPDATE' THEN
        DELETE FROM workflowrunreferences WHERE runid=NEW.id;
    END IF;
    INSERT INTO workflowrunreferences
    SELECT NEW.id, ref.*, ref.resourcetype=2 AND NEW.finishedat IS NULL
    FROM workflow_resource_references(NEW.plan->'definition', NEW.stackid, NEW.policyid) ref
    -- Acquire every Stack in the same order across overlapping workflows.
    ORDER BY ref.resourcetype, ref.resourceid;
    RETURN NULL;
END $$;
CREATE TRIGGER workflow_run_references AFTER INSERT ON workflowruns
    FOR EACH ROW EXECUTE FUNCTION record_workflow_run_references();
-- A progress update changes the mutable plan state, not the saved definition.
CREATE TRIGGER workflow_run_references_changed AFTER UPDATE OF plan, stackid, policyid ON workflowruns
    FOR EACH ROW WHEN (OLD.stackid IS DISTINCT FROM NEW.stackid OR OLD.policyid IS DISTINCT FROM NEW.policyid
        OR OLD.plan->'definition' IS DISTINCT FROM NEW.plan->'definition')
    EXECUTE FUNCTION record_workflow_run_references();

-- Keep historical references for access checks. Release the Stack reservations
-- in the same transaction that records the terminal status.
CREATE FUNCTION settle_workflow_stack_reservations() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE workflowrunreferences SET activestack=(NEW.finishedat IS NULL)
    WHERE runid=NEW.id AND resourcetype=2 AND activestack IS DISTINCT FROM (NEW.finishedat IS NULL);
    RETURN NULL;
END $$;
CREATE TRIGGER workflow_run_reservations AFTER UPDATE OF finishedat ON workflowruns
    FOR EACH ROW WHEN ((OLD.finishedat IS NULL) <> (NEW.finishedat IS NULL))
    EXECUTE FUNCTION settle_workflow_stack_reservations();

INSERT INTO workflowdefinitionreferences
SELECT d.id, ref.* FROM workflowdefinitions d CROSS JOIN LATERAL
    workflow_resource_references(d.definition,
        (d.definition->'targets'->>'stack')::uuid, (d.definition->'targets'->>'policy')::uuid) ref
WHERE NOT (d.definition ? 'deleted');
INSERT INTO workflowrunreferences
SELECT w.id, ref.*, ref.resourcetype=2 AND w.finishedat IS NULL FROM workflowruns w CROSS JOIN LATERAL
    workflow_resource_references(w.plan->'definition', w.stackid, w.policyid) ref;

CREATE INDEX ix_workflowdefinitionreferences_resource ON workflowdefinitionreferences
    (resourcetype, resourceid, definitionid);
CREATE UNIQUE INDEX ix_workflowrunreferences_active_stack ON workflowrunreferences(resourceid)
    WHERE activestack;

-- Only the most recent unadmitted automatic start is shown for the
-- current configuration. Never retain a native error or source payload.
ALTER TABLE workflowdefinitions
    ADD COLUMN triggerrejectedat timestamptz,
    ADD COLUMN triggerrejection text,
    ADD CONSTRAINT workflowdefinitions_triggerrejection_check CHECK (
        (triggerrejectedat IS NULL) = (triggerrejection IS NULL)
        AND triggerrejection IN ('Access','Unavailable','Changed','Busy','Configuration')
    );

CREATE FUNCTION clear_workflow_trigger_rejection() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.triggerrejectedat := NULL;
    NEW.triggerrejection := NULL;
    RETURN NEW;
END $$;
CREATE TRIGGER clear_workflow_trigger_rejection BEFORE UPDATE OF definition ON workflowdefinitions
    FOR EACH ROW WHEN (OLD.triggerrejectedat IS NOT NULL AND
        (OLD.definition - ARRAY['name','description','version','positions'])
        IS DISTINCT FROM (NEW.definition - ARRAY['name','description','version','positions']))
    EXECUTE FUNCTION clear_workflow_trigger_rejection();
