-- A Git ref is mutable. Keep the result of the exact sync with its workflow claim.
ALTER TABLE workflowstepclaims
    ADD COLUMN gitbranch text,
    ADD COLUMN gitassociationversion bigint,
    ADD COLUMN gitcommitsha text,
    ADD COLUMN gitchanged boolean;
CREATE UNIQUE INDEX ix_workflowstepclaims_git_pending ON workflowstepclaims(targetid)
    WHERE kind='GitSync' AND outcome IS NULL;

ALTER TABLE workflowruns DROP CONSTRAINT workflowruns_stage_check,
    ADD CONSTRAINT workflowruns_stage_check CHECK (stage IN ('Backup','Deploy','Health','Notify','Delivering','Delay','Script','Deployment','StackAction','Build','GitSync')),
    DROP CONSTRAINT workflowruns_targets_check,
    ADD CONSTRAINT workflowruns_targets_check CHECK (
        (stackid IS NOT NULL AND policyid IS NOT NULL)
        OR (stackid IS NULL AND policyid IS NULL AND plan IS NOT NULL
            AND stackversion=0 AND policyversion=0
            AND stage IN ('Script','Deployment','Delay','StackAction','Build','GitSync'))
    );

CREATE OR REPLACE FUNCTION workflow_resource_references(doc jsonb, stack_id uuid, policy_id uuid)
RETURNS TABLE(resourcetype integer, resourceid uuid)
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT DISTINCT kind, id
    FROM (
        VALUES (2, stack_id), (16, policy_id), (13, (doc->'event'->>'scriptId')::uuid)
        UNION ALL
        SELECT CASE node->>'kind' WHEN 'GitSync' THEN 4 WHEN 'Build' THEN 18 WHEN 'Deployment' THEN 1 WHEN 'StackAction' THEN 2 WHEN 'Script' THEN 13 END,
               CASE node->>'kind' WHEN 'GitSync' THEN (node->>'gitRepositoryId')::uuid
                                  WHEN 'Build' THEN (node->>'buildProjectId')::uuid
                                  WHEN 'Deployment' THEN (node->>'deploymentId')::uuid
                                  WHEN 'StackAction' THEN (node->>'stackId')::uuid
                                  WHEN 'Script' THEN (node->>'scriptId')::uuid END
        FROM jsonb_array_elements(doc->'nodes') node
    ) refs(kind, id)
    WHERE id IS NOT NULL
$$;
