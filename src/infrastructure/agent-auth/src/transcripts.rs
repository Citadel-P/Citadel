pub fn direct_request(
    audience: &[u8; 32],
    timestamp: &[u8; 8],
    nonce: &[u8; 16],
    method: &str,
    body_hash: &[u8; 32],
) -> Vec<u8> {
    [
        b"citadel-direct-v3\0".as_slice(),
        audience,
        timestamp,
        nonce,
        method.as_bytes(),
        body_hash,
    ]
    .concat()
}

pub fn edge_challenge(timestamp: i64, nonce: &[u8; 32], opening_hash: &[u8; 32]) -> Vec<u8> {
    [
        b"citadel-edge-v3\0".as_slice(),
        &timestamp.to_le_bytes(),
        nonce,
        opening_hash,
    ]
    .concat()
}

/// Fixed-width fields, in order. Never transmit the channel binding.
pub fn direct_session(audience: &[u8; 32], challenge: &[u8; 32], binding: &[u8; 32]) -> Vec<u8> {
    [
        b"citadel-direct-session-v1\0core\0agent\0tls13-h2-X25519MLKEM768\0".as_slice(),
        audience,
        challenge,
        binding,
    ]
    .concat()
}

#[test]
fn session_encoding() {
    let message = direct_session(&[1; 32], &[2; 32], &[3; 32]);
    assert_eq!(
        &message[..message.len() - 96],
        b"citadel-direct-session-v1\0core\0agent\0tls13-h2-X25519MLKEM768\0"
    );
    assert_eq!(
        &message[message.len() - 96..],
        [[1; 32], [2; 32], [3; 32]].concat()
    );
}

// Agent acceptance is independent of the endpoint certificate. Bind it to
// this exact Core proof as well as the audience, challenge and TLS exporter.
pub fn acceptance(opening: &[u8], signature: &[u8]) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    [
        b"citadel-direct-accept-v1\0agent\0core\0".as_slice(),
        &Sha256::digest(opening),
        &Sha256::digest(signature),
    ]
    .concat()
}
