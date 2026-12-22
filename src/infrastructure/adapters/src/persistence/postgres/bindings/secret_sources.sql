SELECT d.*, c.name AS credentialname,
       concat_ws('/', d.id, d.xmin, CASE WHEN c.id IS NOT NULL THEN
           jsonb_build_array(c.id, c.method, c.destination, c.mountpath, c.providerproject,
               c.providerenvironment, c.providerconfig, c.materialrevision,
               (SELECT coalesce(max(g.xmin::text) FILTER (WHERE g.scope='Global'),
                                string_agg(g.xmin::text, ',' ORDER BY g.scope,g.resourceid))
                FROM secretusegrants g WHERE g.secretid=d.id))
       END) AS source_version,
       EXISTS(SELECT FROM secretusegrants g WHERE g.secretid=d.id AND g.scope='Global') AS isglobal
FROM secretdefinitions d
LEFT JOIN credentials c ON c.id=d.credentialid
