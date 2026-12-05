CREATE TABLE containerpolicyfindings (
    containerid uuid PRIMARY KEY REFERENCES containers(id) ON DELETE CASCADE,
    dockercontainerid text NOT NULL,
    platformid uuid NOT NULL REFERENCES platforms(id) ON DELETE CASCADE,
    deploymentid uuid REFERENCES deployments(id) ON DELETE CASCADE,
    stackid uuid REFERENCES stacks(id) ON DELETE CASCADE,
    operationid uuid NOT NULL,
    policyrevision bigint NOT NULL,
    evaluatedat timestamptz NOT NULL,
    findings text[] NOT NULL CHECK (cardinality(findings) <= 64),
    CHECK (num_nonnulls(deploymentid, stackid) = 1)
);
CREATE INDEX ix_containerpolicyfindings_platform ON containerpolicyfindings(platformid);

ALTER TABLE workloadassessments ADD COLUMN findingservices jsonb NOT NULL DEFAULT '{}'::jsonb;

ALTER TABLE stacks ADD COLUMN applyfindings text[] NOT NULL DEFAULT '{}' CHECK (cardinality(applyfindings) <= 64);

ALTER TABLE deployments ADD COLUMN applyfindings jsonb NOT NULL DEFAULT '[]'::jsonb;

CREATE UNIQUE INDEX ux_activityevents_policy_evaluation
ON activityevents(resourceid,eventtype,((info::jsonb)->>'operation_id'))
WHERE eventtype IN ('DeploymentPolicyEvaluated','StackPolicyEvaluated');
