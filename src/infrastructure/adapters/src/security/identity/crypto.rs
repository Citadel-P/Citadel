use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _, phc::PasswordHash};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use citadel_identity::AuthenticatedPrincipalType;
use citadel_identity::{
    AccessTokenClaims, IdentityError, PasswordHasher, RefreshTokenClaims, ServiceAccountTokenCodec,
    SessionTokenCodec, token_digest,
};
use citadel_primitives::ActorId;
use getrandom::fill;
use hmac::{Hmac, Mac};
use jsonwebtoken::{Algorithm as JwtAlgorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

const PASSWORD_PREFIX: &str = "cit_pwd_v1$";
const SECRET_PREFIX: &str = "cit_secret_v2.";
const SESSION_VERSION: &str = "cit_session_v1";
const SERVICE_ACCOUNT_PREFIX: &str = "cit_sa_";
const SERVICE_ACCOUNT_SECRET_BYTES: usize = 32;

pub struct Argon2PasswordHasher {
    argon2: Argon2<'static>,
    dummy_hash: String,
}

impl Default for Argon2PasswordHasher {
    fn default() -> Self {
        let params = Params::new(19_456, 2, 1, None).expect("fixed Argon2 parameters are valid");
        let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let dummy_hash = argon2
            .hash_password_with_salt(b"citadel-invalid-credential", &[0x5a_u8; 16])
            .expect("fixed dummy password can be hashed");
        Self {
            argon2,
            dummy_hash: format!("{PASSWORD_PREFIX}{dummy_hash}"),
        }
    }
}

impl PasswordHasher for Argon2PasswordHasher {
    fn hash(&self, password: &str) -> Result<String, IdentityError> {
        let mut salt_bytes = [0_u8; 16];
        fill(&mut salt_bytes).map_err(|_| IdentityError::Credential)?;
        let hash = self
            .argon2
            .hash_password_with_salt(password.as_bytes(), &salt_bytes);
        salt_bytes.zeroize();
        let hash = hash.map_err(|_| IdentityError::Credential)?;
        Ok(format!("{PASSWORD_PREFIX}{hash}"))
    }

    fn verify(&self, password: &str, encoded_hash: &str) -> bool {
        let Some(encoded_hash) = encoded_hash.strip_prefix(PASSWORD_PREFIX) else {
            return false;
        };
        PasswordHash::new(encoded_hash).is_ok_and(|hash| {
            self.argon2
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
    }

    fn dummy_hash(&self) -> String {
        self.dummy_hash.clone()
    }
}

#[derive(Debug, Clone)]
pub struct JwtSessionTokenCodec {
    encoding: EncodingKey,
    decoding: DecodingKey,
    validation: Validation,
    issuer: String,
    audience: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct JwtClaims {
    ver: String,
    token_type: String,
    sub: String,
    actor_id: Option<Uuid>,
    principal_type: Option<AuthenticatedPrincipalType>,
    session_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    draft_key: Option<String>,
    iss: String,
    aud: String,
    iat: i64,
    nbf: i64,
    exp: i64,
    jti: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    script_run_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    script_attempt_id: Option<Uuid>,
}

impl JwtSessionTokenCodec {
    pub fn new(key: &[u8], issuer: String, audience: String) -> Result<Self, IdentityError> {
        if key.len() < 32 || issuer.trim().is_empty() || audience.trim().is_empty() {
            return Err(IdentityError::Credential);
        }
        // Reuse only the policy. Signature, time and claims are checked on every decode.
        let mut validation = Validation::new(JwtAlgorithm::HS256);
        validation.set_issuer(&[&issuer]);
        validation.set_audience(&[&audience]);
        validation.validate_nbf = true;
        validation.leeway = 0;
        Ok(Self {
            validation,
            encoding: EncodingKey::from_secret(key),
            decoding: DecodingKey::from_secret(key),
            issuer,
            audience,
        })
    }

    fn encode(&self, claims: &JwtClaims) -> Result<String, IdentityError> {
        jsonwebtoken::encode(&Header::new(JwtAlgorithm::HS256), claims, &self.encoding)
            .map_err(|_| IdentityError::Credential)
    }

    fn decode(&self, token: &str, expected_type: &str) -> Result<JwtClaims, IdentityError> {
        let claims = jsonwebtoken::decode::<JwtClaims>(token, &self.decoding, &self.validation)
            .map_err(|_| IdentityError::Credential)?
            .claims;
        if claims.ver != SESSION_VERSION || claims.token_type != expected_type {
            return Err(IdentityError::Credential);
        }
        Ok(claims)
    }
}

impl SessionTokenCodec for JwtSessionTokenCodec {
    fn encode_access(&self, claims: &AccessTokenClaims) -> Result<String, IdentityError> {
        // Only a signed-in browser session can recover its encrypted file drafts.
        // Refresh rotates the token but retains the session until logout.
        let draft_key = match (claims.principal_type, claims.session_id) {
            (AuthenticatedPrincipalType::User, Some(session)) => {
                let mut mac =
                    <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(self.encoding.as_bytes())
                        .map_err(|_| IdentityError::Credential)?;
                mac.update(b"citadel:browser-file-draft:v1:");
                mac.update(session.as_bytes());
                mac.update(claims.subject_id.as_bytes());
                Some(base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes()))
            }
            _ => None,
        };
        self.encode(&JwtClaims {
            draft_key,
            ver: SESSION_VERSION.to_owned(),
            token_type: "access".to_owned(),
            sub: claims.subject_id.to_string(),
            actor_id: Some(claims.actor_id.value()),
            principal_type: Some(claims.principal_type),
            session_id: claims.session_id,
            iss: self.issuer.clone(),
            aud: self.audience.clone(),
            iat: claims.issued_at.timestamp(),
            nbf: claims.issued_at.timestamp(),
            exp: claims.expires_at.timestamp(),
            jti: Uuid::now_v7(),
            script_run_id: claims.script_run_id,
            script_attempt_id: claims.script_attempt_id,
        })
    }

    fn decode_access(&self, token: &str) -> Result<AccessTokenClaims, IdentityError> {
        let claims = self.decode(token, "access")?;
        Ok(AccessTokenClaims {
            session_id: claims.session_id,
            subject_id: Uuid::parse_str(&claims.sub).map_err(|_| IdentityError::Credential)?,
            actor_id: ActorId::new(claims.actor_id.ok_or(IdentityError::Credential)?),
            principal_type: claims.principal_type.ok_or(IdentityError::Credential)?,
            issued_at: timestamp(claims.iat)?,
            expires_at: timestamp(claims.exp)?,
            script_run_id: claims.script_run_id,
            script_attempt_id: claims.script_attempt_id,
        })
    }

    fn encode_refresh(&self, claims: &RefreshTokenClaims) -> Result<String, IdentityError> {
        self.encode(&JwtClaims {
            ver: SESSION_VERSION.to_owned(),
            token_type: "refresh".to_owned(),
            draft_key: None,
            sub: claims.session_id.to_string(),
            actor_id: None,
            principal_type: None,
            session_id: Some(claims.session_id),
            iss: self.issuer.clone(),
            aud: self.audience.clone(),
            iat: claims.issued_at.timestamp(),
            nbf: claims.issued_at.timestamp(),
            exp: claims.expires_at.timestamp(),
            jti: Uuid::now_v7(),
            script_run_id: None,
            script_attempt_id: None,
        })
    }

    fn decode_refresh(&self, token: &str) -> Result<RefreshTokenClaims, IdentityError> {
        let claims = self.decode(token, "refresh")?;
        let session_id = claims.session_id.ok_or(IdentityError::Credential)?;
        if claims.sub != session_id.to_string() {
            return Err(IdentityError::Credential);
        }
        Ok(RefreshTokenClaims {
            session_id,
            issued_at: timestamp(claims.iat)?,
            expires_at: timestamp(claims.exp)?,
        })
    }
}

fn timestamp(value: i64) -> Result<DateTime<Utc>, IdentityError> {
    DateTime::from_timestamp(value, 0).ok_or(IdentityError::Credential)
}

#[derive(Debug, Default)]
pub struct OpaqueServiceAccountTokenCodec;

impl OpaqueServiceAccountTokenCodec {
    pub fn issue(credential_id: Uuid) -> Result<(String, [u8; 32]), IdentityError> {
        let mut secret = Zeroizing::new([0_u8; SERVICE_ACCOUNT_SECRET_BYTES]);
        fill(secret.as_mut()).map_err(|_| IdentityError::Credential)?;
        let digest = token_digest(secret.as_ref());
        let token = format!(
            "{SERVICE_ACCOUNT_PREFIX}{}.{}",
            credential_id.simple(),
            URL_SAFE_NO_PAD.encode(secret.as_ref())
        );
        Ok((token, digest))
    }
}

impl ServiceAccountTokenCodec for OpaqueServiceAccountTokenCodec {
    fn issue(&self, credential_id: Uuid) -> Result<(String, [u8; 32]), IdentityError> {
        Self::issue(credential_id)
    }

    fn parse_and_hash(&self, token: &str) -> Option<(Uuid, [u8; 32])> {
        const TOKEN_LENGTH: usize = 7 + 32 + 1 + 43;
        if !token.is_ascii()
            || token.len() != TOKEN_LENGTH
            || !token.starts_with(SERVICE_ACCOUNT_PREFIX)
        {
            return None;
        }
        let body = &token[SERVICE_ACCOUNT_PREFIX.len()..];
        let (id, encoded_secret) = body.split_once('.')?;
        if id.len() != 32
            || encoded_secret.len() != 43
            || id
                .bytes()
                .any(|byte| !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte))
            || encoded_secret
                .bytes()
                .any(|byte| !byte.is_ascii_alphanumeric() && byte != b'-' && byte != b'_')
        {
            return None;
        }
        let credential_id = Uuid::parse_str(id).ok()?;
        let mut secret = Zeroizing::new([0_u8; SERVICE_ACCOUNT_SECRET_BYTES]);
        let decoded = URL_SAFE_NO_PAD
            .decode_slice(encoded_secret.as_bytes(), secret.as_mut())
            .ok()?;
        if decoded != SERVICE_ACCOUNT_SECRET_BYTES {
            return None;
        }
        Some((credential_id, token_digest(secret.as_ref())))
    }
}

pub struct AesGcmSecretProtector {
    cipher: Aes256Gcm,
    header: String,
}

impl AesGcmSecretProtector {
    pub fn new(key: &[u8]) -> Result<Self, IdentityError> {
        let key: &[u8; 32] = key.try_into().map_err(|_| IdentityError::Credential)?;
        use sha2::Digest;
        let digest = Sha256::new()
            .chain_update(b"citadel.field-key-id.v1")
            .chain_update(key)
            .finalize();
        let id = URL_SAFE_NO_PAD.encode(&digest[..16]);
        Ok(Self {
            header: format!("{SECRET_PREFIX}{id}."),
            cipher: Aes256Gcm::new(key.into()),
        })
    }

    /// Public identifier of this random field key, independent of the envelope version.
    pub fn key_id(&self) -> &str {
        &self.header[SECRET_PREFIX.len()..self.header.len() - 1]
    }

    pub fn protect(&self, plaintext: &[u8]) -> Result<String, IdentityError> {
        self.seal(plaintext, self.header.as_bytes())
    }

    // The instance seed must never be interchangeable with ordinary fields,
    // including user-supplied values that happen to be exactly 32 bytes long.
    fn recovery_aad(&self) -> String {
        format!("{}mfa-recovery-seed", self.header)
    }

    pub(crate) fn protect_recovery_seed(&self, seed: &[u8]) -> Result<String, IdentityError> {
        if seed.len() != 32 {
            return Err(IdentityError::Credential);
        }
        self.seal(seed, self.recovery_aad().as_bytes())
    }

    pub(crate) fn open_recovery_seed(
        &self,
        envelope: &str,
    ) -> Result<Zeroizing<Vec<u8>>, IdentityError> {
        let seed = self.open(envelope, self.recovery_aad().as_bytes())?;
        if seed.len() != 32 {
            return Err(IdentityError::Credential);
        }
        Ok(seed)
    }

    fn seal(&self, plaintext: &[u8], aad: &[u8]) -> Result<String, IdentityError> {
        let mut nonce = [0_u8; 12];
        fill(&mut nonce).map_err(|_| IdentityError::Credential)?;
        let nonce_value = Nonce::from(nonce);
        let encrypted = self
            .cipher
            .encrypt(
                &nonce_value,
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| IdentityError::Credential)?;
        Ok(format!(
            "{}{}.{}",
            self.header,
            URL_SAFE_NO_PAD.encode(nonce),
            URL_SAFE_NO_PAD.encode(encrypted)
        ))
    }

    pub fn unprotect(&self, envelope: &str) -> Result<Zeroizing<Vec<u8>>, IdentityError> {
        self.open(envelope, self.header.as_bytes())
    }

    fn open(&self, envelope: &str, aad: &[u8]) -> Result<Zeroizing<Vec<u8>>, IdentityError> {
        let body = envelope
            .strip_prefix(&self.header)
            .ok_or(IdentityError::Credential)?;
        let (nonce, ciphertext) = body.split_once('.').ok_or(IdentityError::Credential)?;
        let mut nonce_bytes = URL_SAFE_NO_PAD
            .decode(nonce.as_bytes())
            .map_err(|_| IdentityError::Credential)?;
        if nonce_bytes.len() != 12 {
            nonce_bytes.zeroize();
            return Err(IdentityError::Credential);
        }
        let nonce_array: [u8; 12] = nonce_bytes
            .as_slice()
            .try_into()
            .map_err(|_| IdentityError::Credential)?;
        nonce_bytes.zeroize();
        let nonce = Nonce::from(nonce_array);
        let ciphertext = URL_SAFE_NO_PAD
            .decode(ciphertext.as_bytes())
            .map_err(|_| IdentityError::Credential)?;
        let plaintext = self
            .cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: &ciphertext,
                    aad,
                },
            )
            .map_err(|_| IdentityError::Credential)?;
        Ok(Zeroizing::new(plaintext))
    }
}

impl citadel_identity::SecretProtector for AesGcmSecretProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<String, IdentityError> {
        Self::protect(self, plaintext)
    }

    fn unprotect(&self, envelope: &str) -> Result<Zeroizing<Vec<u8>>, IdentityError> {
        Self::unprotect(self, envelope)
    }
}

impl citadel_bindings::SecretProtector for AesGcmSecretProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<String, citadel_bindings::BindingError> {
        Self::protect(self, plaintext).map_err(|_| citadel_bindings::BindingError::Credential)
    }

    fn unprotect(
        &self,
        envelope: &str,
    ) -> Result<Zeroizing<Vec<u8>>, citadel_bindings::BindingError> {
        Self::unprotect(self, envelope).map_err(|_| citadel_bindings::BindingError::Credential)
    }
}

impl citadel_credentials::CredentialProtector for AesGcmSecretProtector {
    fn protect(&self, plaintext: &[u8]) -> Result<String, citadel_credentials::CredentialError> {
        Self::protect(self, plaintext).map_err(|_| citadel_credentials::CredentialError::Credential)
    }

    fn unprotect(
        &self,
        envelope: &str,
    ) -> Result<Zeroizing<Vec<u8>>, citadel_credentials::CredentialError> {
        Self::unprotect(self, envelope)
            .map_err(|_| citadel_credentials::CredentialError::Credential)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_password_hashes_from_argon2_0_5_remain_compatible() {
        // Produced with Argon2 0.5.3, the existing parameters, and a fixed fixture salt.
        let legacy = "cit_pwd_v1$$argon2id$v=19$m=19456,t=2,p=1$WlpaWlpaWlpaWlpaWlpaWg$WDu6f9TCi6253Pzo8FjEuiBD0DwRJAsE31XRdfIA2/M";
        let hasher = Argon2PasswordHasher::default();
        assert!(hasher.verify("legacy-test-password", legacy));
        assert!(!hasher.verify("different-test-password", legacy));
        let reproduced = hasher
            .argon2
            .hash_password_with_salt(b"legacy-test-password", &[0x5a; 16])
            .unwrap();
        assert_eq!(format!("{PASSWORD_PREFIX}{reproduced}"), legacy);
    }

    #[test]
    fn unkeyed_envelopes_are_rejected() {
        // Produced with AES-GCM 0.10.3 using only fixture key/nonce/plaintext.
        let legacy = "cit_secret_v1.AwMDAwMDAwMDAwMD.vfGMEzbFRt--wd0QmDcWYacFtJ5uoo8eSxalZcQ";
        let protector = AesGcmSecretProtector::new(&[9; 32]).unwrap();
        assert!(protector.unprotect(legacy).is_err());
        let different_key = AesGcmSecretProtector::new(&[8; 32]).unwrap();
        assert!(different_key.unprotect(legacy).is_err());
    }

    #[test]
    fn password_hashes_are_versioned_and_reject_unknown_formats() {
        let hasher = Argon2PasswordHasher::default();
        let hash = hasher.hash("correct-horse-battery-staple").unwrap();
        assert!(hash.starts_with(PASSWORD_PREFIX));
        assert!(hasher.verify("correct-horse-battery-staple", &hash));
        assert!(!hasher.verify("wrong-password-is-long-enough", &hash));
        assert!(!hasher.verify(
            "correct-horse-battery-staple",
            &hash[PASSWORD_PREFIX.len()..]
        ));
    }

    #[test]
    fn service_account_tokens_are_exact_and_hash_only_the_random_secret() {
        let id = Uuid::now_v7();
        let (token, expected) = OpaqueServiceAccountTokenCodec::issue(id).unwrap();
        let parsed = OpaqueServiceAccountTokenCodec
            .parse_and_hash(&token)
            .unwrap();
        assert_eq!(parsed, (id, expected));
        assert_eq!(token.len(), 83);
        assert!(
            OpaqueServiceAccountTokenCodec
                .parse_and_hash(&format!("{token}="))
                .is_none()
        );
        assert!(
            OpaqueServiceAccountTokenCodec
                .parse_and_hash(&token.to_ascii_uppercase())
                .is_none()
        );
    }

    #[test]
    fn browser_draft_keys_follow_the_login_session_across_refreshes() {
        let codec =
            JwtSessionTokenCodec::new(&[7_u8; 32], "issuer".into(), "audience".into()).unwrap();
        let now = Utc::now();
        let mut claims = AccessTokenClaims {
            session_id: Some(Uuid::now_v7()),
            subject_id: Uuid::now_v7(),
            actor_id: ActorId::new(Uuid::now_v7()),
            principal_type: AuthenticatedPrincipalType::User,
            issued_at: now,
            expires_at: now + chrono::Duration::minutes(15),
            script_run_id: None,
            script_attempt_id: None,
        };
        let key = |claims: &AccessTokenClaims| {
            let token = codec.encode_access(claims).unwrap();
            codec.decode(&token, "access").unwrap().draft_key
        };
        let first = key(&claims);
        assert!(first.is_some());
        claims.expires_at += chrono::Duration::minutes(5);
        assert_eq!(first, key(&claims));
        claims.session_id = Some(Uuid::now_v7());
        assert_ne!(first, key(&claims));
        claims.principal_type = AuthenticatedPrincipalType::ServiceAccount;
        assert!(key(&claims).is_none());
        claims.principal_type = AuthenticatedPrincipalType::User;
        claims.session_id = None;
        assert!(key(&claims).is_none());
    }

    #[test]
    fn session_tokens_cannot_cross_token_types() {
        let codec =
            JwtSessionTokenCodec::new(&[7_u8; 32], "issuer".into(), "audience".into()).unwrap();
        let now = Utc::now();
        let access = codec
            .encode_access(&AccessTokenClaims {
                session_id: None,
                subject_id: Uuid::now_v7(),
                actor_id: ActorId::new(Uuid::now_v7()),
                principal_type: AuthenticatedPrincipalType::User,
                issued_at: now,
                expires_at: now + chrono::Duration::minutes(15),
                script_run_id: None,
                script_attempt_id: None,
            })
            .unwrap();
        assert!(codec.decode_access(&access).is_ok());
        assert!(codec.decode_refresh(&access).is_err());
        for (issuer, audience) in [("other", "audience"), ("issuer", "other")] {
            let other =
                JwtSessionTokenCodec::new(&[7; 32], issuer.into(), audience.into()).unwrap();
            assert!(other.decode_access(&access).is_err());
        }
        assert!(codec.decode_access(&access).is_ok());

        let run_id = Uuid::now_v7();
        let scripts = codec
            .encode_access(&AccessTokenClaims {
                session_id: None,
                subject_id: Uuid::now_v7(),
                actor_id: ActorId::new(Uuid::now_v7()),
                principal_type: AuthenticatedPrincipalType::ServiceAccount,
                issued_at: now,
                expires_at: now + chrono::Duration::minutes(1),
                script_run_id: Some(run_id),
                script_attempt_id: Some(Uuid::now_v7()),
            })
            .unwrap();
        assert_eq!(
            codec.decode_access(&scripts).unwrap().script_run_id,
            Some(run_id)
        );
    }

    #[test]
    fn recovery_seed_and_ordinary_fields_have_distinct_purposes() {
        let protector = AesGcmSecretProtector::new(&[8; 32]).unwrap();
        let seed = [7; 32];
        let field = protector.protect(&seed).unwrap();
        let protected = protector.protect_recovery_seed(&seed).unwrap();
        assert_eq!(&*protector.open_recovery_seed(&protected).unwrap(), &seed);
        assert!(protector.open_recovery_seed(&field).is_err());
        assert!(protector.unprotect(&protected).is_err());
        assert!(protector.protect_recovery_seed(&[0; 31]).is_err());
    }

    #[test]
    fn secret_envelopes_are_versioned_and_authenticated() {
        let protector = AesGcmSecretProtector::new(&[9_u8; 32]).unwrap();
        let protected = protector.protect(b"sensitive").unwrap();
        assert!(protected.starts_with(SECRET_PREFIX));
        assert_eq!(
            protector.unprotect(&protected).unwrap().as_slice(),
            b"sensitive"
        );
        let other = AesGcmSecretProtector::new(&[8; 32]).unwrap();
        assert_ne!(other.key_id(), protector.key_id());
        assert!(other.unprotect(&protected).is_err());
        let relabeled = protected.replace(protector.key_id(), other.key_id());
        assert!(protector.unprotect(&relabeled).is_err());
        assert!(other.unprotect(&relabeled).is_err());
        let body = protected.strip_prefix(&protector.header).unwrap();
        let (nonce, ciphertext) = body.split_once('.').unwrap();
        let mut corrupted = URL_SAFE_NO_PAD.decode(ciphertext).unwrap();
        corrupted[0] ^= 1;
        let corrupted = format!(
            "{}{nonce}.{}",
            protector.header,
            URL_SAFE_NO_PAD.encode(corrupted)
        );
        assert!(protector.unprotect(&corrupted).is_err());
    }
}
