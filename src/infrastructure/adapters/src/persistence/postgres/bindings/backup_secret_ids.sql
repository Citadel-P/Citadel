SELECT unnest(ARRAY[
    passwordsecretid,
    (spec->>'accessKeySecretId')::uuid,
    (spec->>'secretKeySecretId')::uuid,
    (spec->>'sessionTokenSecretId')::uuid
]) AS secretid
FROM backuprepositories
