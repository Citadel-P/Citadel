use std::sync::{Arc, OnceLock};

use aws_lc_rs::{
    error::Unspecified,
    hkdf::{HKDF_SHA256, Salt},
    signature::{KeyPair, ML_DSA_44, ML_DSA_44_SIGNING, PqdsaKeyPair, UnparsedPublicKey},
};
use ed25519_dalek::{Signature, Signer};
use zeroize::Zeroizing;

pub const PUBLIC_KEY_LEN: usize = ed25519_dalek::PUBLIC_KEY_LENGTH + 1312;
pub const SIGNATURE_LEN: usize = ed25519_dalek::SIGNATURE_LENGTH + 2420;

pub struct SigningKey {
    ed: ed25519_dalek::SigningKey,
    ml: PqdsaKeyPair,
    public: OnceLock<VerifyingKey>,
}

impl SigningKey {
    // Only the root is persisted. These labels are part of the recovery format.
    pub fn from_bytes(root: &[u8; 32]) -> Result<Self, Unspecified> {
        let prk = Salt::new(HKDF_SHA256, b"citadel-agent-signing-v3").extract(root);
        let mut seed = Zeroizing::new([0; 32]);
        prk.expand(&[b"Ed25519"], HKDF_SHA256)?
            .fill(seed.as_mut())?;
        let ed = ed25519_dalek::SigningKey::from_bytes(&seed);
        prk.expand(&[b"ML-DSA-44"], HKDF_SHA256)?
            .fill(seed.as_mut())?;
        let ml = PqdsaKeyPair::from_seed(&ML_DSA_44_SIGNING, seed.as_ref())?;
        Ok(Self {
            ed,
            ml,
            public: OnceLock::new(),
        })
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.public
            .get_or_init(|| {
                let ed = self.ed.verifying_key();
                let bytes = [ed.as_bytes().as_slice(), self.ml.public_key().as_ref()].concat();
                VerifyingKey {
                    ed,
                    bytes: bytes.into(),
                }
            })
            .clone()
    }

    pub fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Unspecified> {
        let mut signature = vec![0; SIGNATURE_LEN];
        self.sign_into(message, &mut signature)?;
        Ok(signature)
    }

    pub fn sign_into(&self, message: &[u8], signature: &mut [u8]) -> Result<(), Unspecified> {
        if signature.len() != SIGNATURE_LEN {
            return Err(Unspecified);
        }
        let (ed, ml) = signature.split_at_mut(ed25519_dalek::SIGNATURE_LENGTH);
        ed.copy_from_slice(&self.ed.sign(message).to_bytes());
        if self.ml.sign(message, ml)? != ml.len() {
            return Err(Unspecified);
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct VerifyingKey {
    ed: ed25519_dalek::VerifyingKey,
    bytes: Arc<[u8]>,
}

impl VerifyingKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Unspecified> {
        if bytes.len() != PUBLIC_KEY_LEN {
            return Err(Unspecified);
        }
        let ed = ed25519_dalek::VerifyingKey::from_bytes(
            bytes[..ed25519_dalek::PUBLIC_KEY_LENGTH]
                .try_into()
                .map_err(|_| Unspecified)?,
        )
        .map_err(|_| Unspecified)?;
        if ed.is_weak() {
            return Err(Unspecified);
        }
        Ok(Self {
            ed,
            bytes: bytes.into(),
        })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<(), Unspecified> {
        if signature.len() != SIGNATURE_LEN {
            return Err(Unspecified);
        }
        let (ed, ml) = signature.split_at(ed25519_dalek::SIGNATURE_LENGTH);
        let ed = Signature::from_slice(ed).map_err(|_| Unspecified)?;
        self.ed
            .verify_strict(message, &ed)
            .map_err(|_| Unspecified)?;
        UnparsedPublicKey::new(&ML_DSA_44, &self.bytes[ed25519_dalek::PUBLIC_KEY_LENGTH..])
            .verify(message, ml)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caller_buffer_requires_the_complete_hybrid_signature() {
        let key = SigningKey::from_bytes(&[7; 32]).unwrap();
        let mut bytes = [0; SIGNATURE_LEN + 1];
        assert!(key.sign_into(b"test", &mut bytes).is_err());
        assert!(
            key.sign_into(b"test", &mut bytes[..SIGNATURE_LEN - 1])
                .is_err()
        );
        let signature = &mut bytes[..SIGNATURE_LEN];
        key.sign_into(b"test", signature).unwrap();
        key.verifying_key().verify(b"test", signature).unwrap();
    }

    #[test]
    fn public_encoding_is_shared_only_within_one_signing_identity() {
        let key = SigningKey::from_bytes(&[7; 32]).unwrap();
        let other = SigningKey::from_bytes(&[8; 32]).unwrap();
        let first = key.verifying_key();
        assert!(Arc::ptr_eq(&first.bytes, &key.verifying_key().bytes));
        assert_ne!(first.as_bytes(), other.verifying_key().as_bytes());
    }

    #[test]
    fn both_signatures_must_match_the_same_message_and_identity() {
        let key = SigningKey::from_bytes(&[7; 32]).unwrap();
        let other = SigningKey::from_bytes(&[8; 32]).unwrap();
        let public = VerifyingKey::from_bytes(key.verifying_key().as_bytes()).unwrap();
        let message = b"request";
        let signature = key.sign(message).unwrap();
        public.verify(message, &signature).unwrap();
        assert!(public.verify(b"another request", &signature).is_err());
        assert!(public.verify(message, &signature[..64]).is_err());
        assert!(public.verify(message, &signature[64..]).is_err());
        let mut mixed = other.sign(message).unwrap();
        mixed[..64].copy_from_slice(&signature[..64]);
        assert!(public.verify(message, &mixed).is_err());
        assert!(other.verifying_key().verify(message, &mixed).is_err());
        let mut extended = signature;
        extended.push(0);
        assert!(public.verify(message, &extended).is_err());
    }

    #[test]
    fn only_a_complete_public_key_is_accepted() {
        let key = SigningKey::from_bytes(&[7; 32]).unwrap().verifying_key();
        let bytes = key.as_bytes();
        assert_eq!(bytes.len(), 1344);
        assert!(VerifyingKey::from_bytes(&bytes[..32]).is_err());
        assert!(VerifyingKey::from_bytes(&bytes[32..]).is_err());
        assert!(VerifyingKey::from_bytes(&[0; PUBLIC_KEY_LEN]).is_err());
        assert!(VerifyingKey::from_bytes(&[0; PUBLIC_KEY_LEN + 1]).is_err());
    }
}
