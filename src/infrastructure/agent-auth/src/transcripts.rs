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
