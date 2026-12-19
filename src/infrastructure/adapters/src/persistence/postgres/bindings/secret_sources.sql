SELECT d.*, c.name AS credentialname,
       concat_ws('/', d.id, d.xmin, CASE WHEN c.id IS NOT NULL THEN
           jsonb_build_array(c.id, c.destination, c.mountpath, c.materialrevision)
       END) AS source_version,
       EXISTS(SELECT FROM secretusegrants g WHERE g.secretid=d.id AND g.scope='Global') AS isglobal
FROM secretdefinitions d
LEFT JOIN credentials c ON c.id=d.credentialid
