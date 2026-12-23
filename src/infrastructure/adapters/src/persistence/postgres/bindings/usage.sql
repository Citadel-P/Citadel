SELECT bindingid, secretid, kind, id, name FROM consumers c
WHERE EXISTS (SELECT FROM grants WHERE resourcetype=11 AND resourceid IS NULL)
  AND (bindingid IS NOT NULL OR EXISTS (
      SELECT FROM secretusegrants g WHERE g.secretid=c.secretid AND g.scope='Global'
  ))
ORDER BY name, kind, id, bindingid, secretid
