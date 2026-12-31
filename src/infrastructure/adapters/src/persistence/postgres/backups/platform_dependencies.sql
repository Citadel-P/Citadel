SELECT status, nexttransition FROM platforms WHERE id IN (
    NULLIF(COALESCE(p.source->>'platformId',p.source->>'PlatformId'),'')::uuid,
    NULLIF(COALESCE(r.spec->>'platformId',r.spec->>'PlatformId'),'')::uuid,
    (SELECT platformid FROM deployments WHERE id=COALESCE(p.source->>'deploymentId',p.source->>'DeploymentId')::uuid),
    (SELECT sr.platformid FROM stacks s JOIN stackreleases sr ON sr.id=s.currentstackreleaseid WHERE s.id=COALESCE(p.source->>'stackId',p.source->>'StackId')::uuid),
    (SELECT platformid FROM swarmservices WHERE id=COALESCE(p.source->>'swarmServiceId',p.source->>'SwarmServiceId')::uuid)
)
