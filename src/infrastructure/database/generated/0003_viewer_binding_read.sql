INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions)
VALUES ('b92f9d9b-a4eb-44e3-9f04-cfdfe33a3ea2', 1, 11, '30000000-0000-0000-0000-000000000003', 0);

-- Initialized under the Core lease before serving MFA requests. The random
-- recovery seed is encrypted with the active field key and survives rotation.
ALTER TABLE instancesetupstates ADD COLUMN protectedrecoveryseed text;

-- Resealing a webhook changes its envelope, never Git inputs or build IDs.
CREATE OR REPLACE TRIGGER stack_release_git_check_inputs
BEFORE UPDATE OF spec, source ON stackreleases FOR EACH ROW
WHEN ((OLD.spec #- '{Webhook,Secret}') IS DISTINCT FROM (NEW.spec #- '{Webhook,Secret}')
      OR OLD.source::jsonb IS DISTINCT FROM NEW.source::jsonb)
EXECUTE FUNCTION advance_stack_git_check_revision();

CREATE OR REPLACE TRIGGER stack_release_build_references
AFTER INSERT OR DELETE ON stackreleases FOR EACH ROW
EXECUTE FUNCTION record_build_spec_ids();

CREATE TRIGGER stack_release_build_references_changed
AFTER UPDATE OF spec, id ON stackreleases FOR EACH ROW
WHEN (OLD.id IS DISTINCT FROM NEW.id OR
      (OLD.spec #- '{Webhook,Secret}') IS DISTINCT FROM (NEW.spec #- '{Webhook,Secret}'))
EXECUTE FUNCTION record_build_spec_ids();

-- Only public identity material. Keep revoked entries across process restarts.
CREATE TABLE directagentenrollments (
    targetkind text NOT NULL CHECK (targetkind IN ('Platform','BuildAgentPool')),
    targetid uuid NOT NULL,
    policy text NOT NULL CHECK (policy IN ('Signed','Bound','Revoked')),
    publickey text,
    managedbyfile boolean NOT NULL DEFAULT false,
    revision bigint NOT NULL CHECK (revision > 0),
    changedat timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (targetkind, targetid),
    CHECK ((policy = 'Bound') = (publickey IS NOT NULL)),
    CHECK (NOT managedbyfile OR policy <> 'Signed')
);
