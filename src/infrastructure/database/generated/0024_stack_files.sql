-- Releases retain an immutable file set. Content never enters release JSON.
CREATE TABLE stackfilerevisions (
    stackid uuid NOT NULL REFERENCES stacks(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    id uuid NOT NULL,
    kind text NOT NULL CHECK (kind IN ('Environment','Config')),
    encryptedcontent text NOT NULL,
    createdbyactorid uuid NOT NULL,
    createdat timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (stackid, id)
);
CREATE TABLE stackfilesets (
    stackid uuid NOT NULL REFERENCES stacks(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    id uuid NOT NULL,
    files jsonb NOT NULL CHECK (jsonb_typeof(files)='array'),
    createdbyactorid uuid NOT NULL,
    createdat timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (stackid, id)
);
CREATE TABLE stackfileaudit (
    id uuid PRIMARY KEY,
    stackid uuid NOT NULL,
    filesetid uuid,
    actorid uuid NOT NULL,
    action text NOT NULL CHECK (action IN ('Save','Reveal','Download')),
    paths text[] NOT NULL,
    createdat timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE workloadconfigfiles (
    id uuid PRIMARY KEY,
    deploymentid uuid REFERENCES deployments(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    swarmserviceid uuid REFERENCES swarmservices(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    content text NOT NULL CHECK (octet_length(content)<=512000),
    CHECK (num_nonnulls(deploymentid,swarmserviceid)=1)
);
CREATE INDEX workloadconfigfiles_deployment ON workloadconfigfiles(deploymentid);
CREATE INDEX workloadconfigfiles_service ON workloadconfigfiles(swarmserviceid);

-- Only a successful full Apply acknowledges the desired attachment set.
ALTER TABLE stacks ADD COLUMN lastappliedfilesetid uuid;
