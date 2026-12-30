-- SOPS identities are bound to a Stack source and cannot act as scalar providers.
ALTER TABLE credentials DROP CONSTRAINT credential_method,
    ADD CONSTRAINT credential_method CHECK (
        (usage='Git' AND method IN ('Basic','Token','SshKey')) OR
        (usage='Registry' AND method IN ('DockerHub','GitHub','Custom')) OR
        (usage='SecretProvider' AND method IN ('VaultKvV2','Infisical','Doppler')) OR
        (usage='Sops' AND method='SopsAge'));
