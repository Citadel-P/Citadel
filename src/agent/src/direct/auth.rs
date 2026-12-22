//! Authenticate the first protobuf frame before decoding can reorder map entries.
use std::{
    collections::{BTreeMap, HashSet},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    extract::{Request, State},
    middleware::Next,
    response::Response,
};
use base64::{
    Engine as _, alphabet,
    engine::{
        DecodePaddingMode,
        general_purpose::{GeneralPurpose, GeneralPurposeConfig},
    },
};
use bytes::{Bytes, BytesMut};
use citadel_agent_auth::{SIGNATURE_LEN, VerifyingKey};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tonic::{Status, metadata::MetadataMap};

const CLOCK_SKEW: i64 = 60;
const NONCE_CAPACITY: usize = 65_536;

// Only constructed after the recipient, method and signature have been verified.
struct VerifiedOpening {
    timestamp: i64,
    nonce: [u8; 16],
    hash: [u8; 32],
}

#[derive(Default)]
struct ReplayCache {
    live: HashSet<[u8; 16]>,
    by_expiry: BTreeMap<i64, Vec<[u8; 16]>>,
}

impl ReplayCache {
    fn record(&mut self, nonce: [u8; 16], expires: i64, now: i64) -> Result<(), Status> {
        // Signed timestamps may arrive out of order. The last second is inclusive.
        while let Some(entry) = self.by_expiry.first_entry() {
            if *entry.key() >= now {
                break;
            }
            for expired in entry.remove() {
                self.live.remove(&expired);
            }
        }
        if self.live.contains(&nonce) {
            return Err(Status::unauthenticated("Replay attack detected"));
        }
        if self.live.len() >= NONCE_CAPACITY {
            return Err(Status::resource_exhausted(
                "Replay protection capacity reached",
            ));
        }
        self.live.insert(nonce);
        self.by_expiry.entry(expires).or_default().push(nonce);
        Ok(())
    }
}

pub struct Verifier {
    key: VerifyingKey,
    audience: [u8; 32],
    openings: std::sync::Arc<tokio::sync::Semaphore>,
    waiting: tokio::sync::Semaphore,
    shutdown: tokio_util::sync::CancellationToken,
    nonces: Mutex<ReplayCache>,
}

impl Verifier {
    pub fn new(key: VerifyingKey, audience: &str) -> Self {
        Self {
            key,
            audience: Sha256::digest(audience.as_bytes()).into(),
            openings: std::sync::Arc::new(tokio::sync::Semaphore::new(8)),
            waiting: tokio::sync::Semaphore::new(16),
            shutdown: tokio_util::sync::CancellationToken::new(),
            nonces: Mutex::default(),
        }
    }

    pub fn with_shutdown(mut self, shutdown: tokio_util::sync::CancellationToken) -> Self {
        self.shutdown = shutdown;
        self
    }

    fn verify_header(
        &self,
        metadata: &MetadataMap,
        method: &str,
        now: i64,
    ) -> Result<VerifiedOpening, Status> {
        let audience = binary::<32>(metadata, "x-audience-sha256-bin")?;
        if !bool::from(audience.ct_eq(&self.audience)) {
            return Err(Status::unauthenticated("Wrong Agent audience"));
        }
        let timestamp = binary::<8>(metadata, "x-timestamp-bin")?;
        let nonce = binary::<16>(metadata, "x-nonce-bin")?;
        let hash = binary::<32>(metadata, "x-content-sha256-bin")?;
        let signature = binary::<SIGNATURE_LEN>(metadata, "x-signature-bin")?;
        if i64::from_le_bytes(timestamp).abs_diff(now) > CLOCK_SKEW as u64 {
            return Err(Status::unauthenticated("Request expired"));
        }
        let signed =
            citadel_agent_auth::direct_request(&audience, &timestamp, &nonce, method, &hash);
        self.key
            .verify(&signed, &signature)
            .map_err(|_| Status::unauthenticated("Invalid signature"))?;
        Ok(VerifiedOpening {
            timestamp: i64::from_le_bytes(timestamp),
            nonce,
            hash,
        })
    }

    #[cfg(test)]
    fn verify(
        &self,
        metadata: &MetadataMap,
        method: &str,
        body: &[u8],
        now: i64,
    ) -> Result<(), Status> {
        let opening = self.verify_header(metadata, method, now)?;
        self.verify_body(opening, body, now)
    }

    fn verify_body(&self, opening: VerifiedOpening, body: &[u8], now: i64) -> Result<(), Status> {
        let VerifiedOpening {
            timestamp: time,
            nonce,
            hash,
        } = opening;
        // Receiving the opening body may take long enough for the signature to expire.
        if time.abs_diff(now) > CLOCK_SKEW as u64 {
            return Err(Status::unauthenticated("Request expired"));
        }
        if !bool::from(Sha256::digest(body).as_slice().ct_eq(&hash)) {
            return Err(Status::unauthenticated("Payload hash mismatch"));
        }
        let mut nonces = self
            .nonces
            .lock()
            .map_err(|_| Status::internal("Replay protection unavailable"))?;
        nonces.record(nonce, time.saturating_add(CLOCK_SKEW), now)
    }
}

fn binary<const N: usize>(metadata: &MetadataMap, key: &'static str) -> Result<[u8; N], Status> {
    let mut values = metadata.get_all_bin(key).iter();
    let value = values
        .next()
        .ok_or_else(|| Status::unauthenticated("Missing security headers"))?;
    if values.next().is_some() {
        return Err(Status::unauthenticated("Duplicate security headers"));
    }
    // Match Tonic's padded and unpadded binary metadata without a temporary Vec.
    const GRPC_BASE64: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    let mut bytes = [0; N];
    if GRPC_BASE64.decode_slice(value.as_encoded_bytes(), &mut bytes) != Ok(N) {
        return Err(Status::unauthenticated("Invalid security headers"));
    }
    Ok(bytes)
}

pub async fn authenticate(
    State(verifier): State<std::sync::Arc<Verifier>>,
    request: Request,
    next: Next,
) -> Response {
    let deadline = match request
        .headers()
        .get("grpc-timeout")
        .map(parse_timeout)
        .transpose()
    {
        Ok(value) => value.and_then(|duration| tokio::time::Instant::now().checked_add(duration)),
        Err(status) => return status.into_http(),
    };
    let shutdown = verifier.shutdown.clone();
    let call = async {
        match authenticated(verifier, request).await {
            Ok(request) => next.run(request).await,
            Err(status) => status.into_http(),
        }
    };
    let call = async {
        tokio::select! { ()=shutdown.cancelled()=>Status::cancelled("Agent shutting down").into_http(), response=call=>response }
    };
    let Some(deadline) = deadline else {
        return call.await;
    };
    let response = match tokio::time::timeout_at(deadline, call).await {
        Ok(response) => response,
        Err(_) => return Status::deadline_exceeded("Request deadline exceeded").into_http(),
    };
    let (parts, mut body) = response.into_parts();
    let stream = async_stream::stream! {
        loop {
            match tokio::time::timeout_at(deadline,body.frame()).await {
                Ok(Some(frame))=>yield frame,
                Ok(None)=>break,
                Err(_)=>{
                    let mut trailers=axum::http::HeaderMap::new();
                    Status::deadline_exceeded("Request deadline exceeded").add_header(&mut trailers).expect("valid status");
                    yield Ok(http_body::Frame::trailers(trailers));
                    break;
                }
            }
        }
    };
    Response::from_parts(parts, Body::new(http_body_util::StreamBody::new(stream)))
}
fn parse_timeout(value: &axum::http::HeaderValue) -> Result<std::time::Duration, Status> {
    let invalid = || Status::invalid_argument("Invalid gRPC timeout");
    let value = value.to_str().map_err(|_| invalid())?;
    if !(2..=9).contains(&value.len()) {
        return Err(invalid());
    }
    let (amount, unit) = value.split_at(value.len() - 1);
    if !amount.bytes().all(|v| v.is_ascii_digit()) {
        return Err(invalid());
    }
    let amount = amount.parse::<u64>().map_err(|_| invalid())?;
    Ok(match unit {
        "H" => std::time::Duration::from_secs(amount * 3600),
        "M" => std::time::Duration::from_secs(amount * 60),
        "S" => std::time::Duration::from_secs(amount),
        "m" => std::time::Duration::from_millis(amount),
        "u" => std::time::Duration::from_micros(amount),
        "n" => std::time::Duration::from_nanos(amount),
        _ => return Err(invalid()),
    })
}

async fn authenticated(
    verifier: std::sync::Arc<Verifier>,
    request: Request,
) -> Result<Request, Status> {
    let (mut parts, body) = request.into_parts();
    let metadata = MetadataMap::from_headers(std::mem::take(&mut parts.headers));
    // A request sent on a pending socket must never inherit authentication
    // while it waits for an opening permit.
    let bound = super::session::bound(&parts.extensions)?;
    if bound
        && (binary::<32>(&metadata, "x-audience-sha256-bin")? != verifier.audience
            || [
                "x-signature-bin",
                "x-timestamp-bin",
                "x-nonce-bin",
                "x-content-sha256-bin",
            ]
            .iter()
            .any(|k| metadata.contains_key(*k)))
    {
        return Err(Status::unauthenticated("Invalid session metadata"));
    }
    // Reject unauthenticated callers without polling their body. The permit also
    // bounds signature verification work and aggregate opening-frame memory.
    // One bounded queue per Agent across all connections. Do not read bodies
    // while waiting. The outer RPC deadline and shutdown cover admission too.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let waiting = verifier
        .waiting
        .try_acquire()
        .map_err(|_| Status::resource_exhausted("Too many opening requests"))?;
    let _permit = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        verifier.openings.acquire(),
    )
    .await
    .map_err(|_| Status::resource_exhausted("Too many opening requests"))?
    .map_err(|_| Status::unavailable("Agent shutting down"))?;
    drop(waiting);
    let verified = if bound {
        super::session::bound(&parts.extensions)?;
        None
    } else {
        Some(verifier.verify_header(&metadata, parts.uri.path(), unix_time()?)?)
    };
    parts.headers = metadata.into_headers();
    let mut stream = http_body_util::BodyStream::new(body);
    let mut remainder = None;
    let mut opening = Bytes::new();
    let size = tokio::time::timeout_at(deadline, async {
        loop {
            if opening.len() >= 5 {
                if opening[0] != 0 {
                    return Err(Status::unimplemented(
                        "Compressed request messages are not supported",
                    ));
                }
                let size = u32::from_be_bytes(opening[1..5].try_into().expect("four length bytes"))
                    as usize;
                if size > super::MAX_MESSAGE_BYTES {
                    return Err(Status::resource_exhausted("Request exceeds 16 MiB"));
                }
                if opening.len() >= size + 5 {
                    return Ok(size);
                }
            }
            let mut chunk = stream
                .next()
                .await
                .ok_or_else(|| Status::unauthenticated("Missing signed opening message"))?
                .map_err(|_| Status::cancelled("Request body disconnected"))?
                .into_data()
                .map_err(|_| Status::unauthenticated("Incomplete signed opening message"))?;
            let limit = super::MAX_MESSAGE_BYTES + 5;
            if chunk.len() > limit {
                return Err(Status::resource_exhausted("Opening request exceeds 16 MiB"));
            }
            // The last transport chunk can also contain subsequent messages.
            // Keep the aggregate opening buffer bounded without dropping them.
            if chunk.len() > limit - opening.len() {
                remainder = Some(chunk.split_off(limit - opening.len()));
            }
            // The common single-chunk opening can be verified and replayed
            // to Tonic directly. Only fragmented messages need assembly.
            if opening.is_empty() {
                opening = chunk;
            } else {
                let mut joined = std::mem::take(&mut opening)
                    .try_into_mut()
                    .unwrap_or_else(|bytes| BytesMut::from(bytes.as_ref()));
                joined.extend_from_slice(&chunk);
                opening = joined.freeze();
            }
        }
    })
    .await
    .map_err(|_| Status::deadline_exceeded("Opening message timed out"))??;
    if let Some(verified) = verified {
        verifier.verify_body(verified, &opening[5..5 + size], unix_time()?)?;
    } else {
        super::session::bound(&parts.extensions)?;
    }
    let prefix = std::iter::once(opening)
        .chain(remainder)
        .map(|data| Ok::<_, axum::Error>(http_body::Frame::data(data)));
    let restored = futures_util::stream::iter(prefix).chain(stream);
    Ok(Request::from_parts(
        parts,
        Body::new(http_body_util::StreamBody::new(restored)),
    ))
}

fn unix_time() -> Result<i64, Status> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Status::internal("System clock unavailable"))?
        .as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use citadel_agent_auth::SigningKey;
    use tonic::metadata::MetadataValue;

    #[test]
    fn security_headers_match_tonic_decoding_and_require_exact_length() {
        fn check<const N: usize>(encoded: &[u8]) {
            let mut headers = axum::http::HeaderMap::new();
            headers.insert(
                "test-bin",
                axum::http::HeaderValue::from_bytes(encoded).unwrap(),
            );
            let metadata = MetadataMap::from_headers(headers);
            let expected = metadata
                .get_bin("test-bin")
                .unwrap()
                .to_bytes()
                .ok()
                .and_then(|bytes| <[u8; N]>::try_from(bytes.as_ref()).ok());
            assert_eq!(binary::<N>(&metadata, "test-bin").ok(), expected);
        }
        for value in [
            "", "+w", "+w=", "+w==", "+x==", "_w==", "AAE=", "AA==!", "AAAA",
        ] {
            check::<1>(value.as_bytes());
        }
        check::<8>(MetadataValue::from_bytes(&[255; 8]).as_encoded_bytes());
        check::<16>(MetadataValue::from_bytes(&[255; 16]).as_encoded_bytes());
        check::<32>(MetadataValue::from_bytes(&[255; 32]).as_encoded_bytes());
        check::<SIGNATURE_LEN>(MetadataValue::from_bytes(&[255; SIGNATURE_LEN]).as_encoded_bytes());
    }

    fn signed(body: &[u8], method: &str, timestamp: i64, nonce: [u8; 16]) -> MetadataMap {
        let key = SigningKey::from_bytes(&[42; 32]).unwrap();
        let timestamp = timestamp.to_le_bytes();
        let hash = Sha256::digest(body);
        let audience = Sha256::digest(b"7fb4c244-485a-4b80-9611-b29e456adf65");
        let payload = [
            b"citadel-direct-v3\0".as_slice(),
            &audience,
            &timestamp[..],
            &nonce,
            method.as_bytes(),
            &hash,
        ]
        .concat();
        let mut metadata = MetadataMap::new();
        for (name, bytes) in [
            ("x-audience-sha256-bin", &audience[..]),
            ("x-timestamp-bin", &timestamp[..]),
            ("x-nonce-bin", &nonce),
            ("x-content-sha256-bin", &hash),
            ("x-signature-bin", &key.sign(&payload).unwrap()),
        ] {
            metadata.insert_bin(name, MetadataValue::from_bytes(bytes));
        }
        metadata
    }
    fn verifier() -> Verifier {
        Verifier::new(
            SigningKey::from_bytes(&[42; 32]).unwrap().verifying_key(),
            "7fb4c244-485a-4b80-9611-b29e456adf65",
        )
    }

    #[tokio::test(start_paused = true)]
    async fn pending_socket_cannot_queue_behind_authenticated_openings() {
        use tower::ServiceExt;
        let v = std::sync::Arc::new(verifier());
        let _busy = v.openings.clone().acquire_many_owned(8).await.unwrap();
        let router = axum::Router::new()
            .route("/call", axum::routing::post(|| async { "unexpected" }))
            .layer(axum::middleware::from_fn_with_state(v, authenticate));
        let agent = std::sync::Arc::new(SigningKey::from_bytes(&[17; 32]).unwrap());
        let router = crate::direct::session::routes(
            router,
            "fixture",
            SigningKey::from_bytes(&[42; 32]).unwrap().verifying_key(),
            agent,
        );
        let start = tokio::time::Instant::now();
        let response = router
            .oneshot(Request::post("/call").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.headers()["grpc-status"], "16");
        assert_eq!(start.elapsed(), std::time::Duration::ZERO);
    }

    #[test]
    fn method_body_timestamp_and_key_are_authenticated_before_nonce_is_consumed() {
        let method = "/citadel.volumes.v1.VolumeService/Create";
        let v = verifier();
        let metadata = signed(b"payload", method, 1000, [1; 16]);
        for (path, body, now) in [
            ("/other", &b"payload"[..], 1000),
            (method, &b"changed"[..], 1000),
            (method, &b"payload"[..], 1061),
        ] {
            assert_eq!(
                v.verify(&metadata, path, body, now).unwrap_err().code(),
                tonic::Code::Unauthenticated
            );
        }
        assert!(v.verify(&metadata, method, b"payload", 1060).is_ok());
        assert_eq!(
            v.verify(&metadata, method, b"payload", 1060)
                .unwrap_err()
                .code(),
            tonic::Code::Unauthenticated
        );
        let other = Verifier::new(
            SigningKey::from_bytes(&[43; 32]).unwrap().verifying_key(),
            "7fb4c244-485a-4b80-9611-b29e456adf65",
        );
        assert!(other.verify(&metadata, method, b"payload", 1000).is_err());
    }

    #[test]
    fn opening_expiry_is_rechecked_after_body_arrives_without_consuming_nonce() {
        let verifier = verifier();
        let metadata = signed(b"payload", "/call", 1000, [1; 16]);
        let opening = verifier.verify_header(&metadata, "/call", 1060).unwrap();
        assert_eq!(
            verifier
                .verify_body(opening, b"payload", 1061)
                .unwrap_err()
                .code(),
            tonic::Code::Unauthenticated
        );
        assert!(verifier.nonces.lock().unwrap().live.is_empty());
    }

    #[test]
    fn replay_expiry_is_independent_of_arrival_order() {
        let mut cache = ReplayCache::default();
        cache.record([1; 16], 1100, 1000).unwrap();
        cache.record([2; 16], 1010, 1000).unwrap();
        assert!(cache.record([2; 16], 1050, 1010).is_err());
        cache.record([2; 16], 1050, 1011).unwrap();
        assert!(cache.record([1; 16], 1100, 1051).is_err());
        assert_eq!(cache.live.len(), 1);
    }

    #[test]
    fn future_timestamps_keep_nonces_until_the_last_acceptable_second() {
        let v = verifier();
        let metadata = signed(b"", "/call", 1060, [2; 16]);
        v.verify(&metadata, "/call", b"", 1000).unwrap();
        assert!(v.verify(&metadata, "/call", b"", 1120).is_err());
        // A newly signed use of the same nonce remains rejected until expiry.
        let next = signed(b"", "/call", 1121, [2; 16]);
        assert!(v.verify(&next, "/call", b"", 1121).is_ok());
        for timestamp in [i64::MIN, i64::MAX, 939, 1061] {
            assert!(
                v.verify(
                    &signed(b"", "/call", timestamp, [3; 16]),
                    "/call",
                    b"",
                    1000
                )
                .is_err()
            );
        }
    }

    #[test]
    fn malformed_or_duplicate_headers_are_rejected() {
        for (name, length) in [
            ("x-audience-sha256-bin", 32),
            ("x-timestamp-bin", 8),
            ("x-nonce-bin", 16),
            ("x-content-sha256-bin", 32),
            ("x-signature-bin", SIGNATURE_LEN),
        ] {
            for bad in [length - 1, length + 1] {
                let mut metadata = signed(b"", "/call", 1000, [1; 16]);
                metadata.insert_bin(name, MetadataValue::from_bytes(&vec![0; bad]));
                assert!(verifier().verify(&metadata, "/call", b"", 1000).is_err());
            }
            let mut metadata = signed(b"", "/call", 1000, [1; 16]);
            metadata.append_bin(name, MetadataValue::from_bytes(&vec![0; length]));
            assert!(verifier().verify(&metadata, "/call", b"", 1000).is_err());
        }
        assert!(
            verifier()
                .verify(&MetadataMap::new(), "/call", b"", 1000)
                .is_err()
        );
    }

    #[test]
    fn concurrent_replays_have_exactly_one_winner_and_capacity_fails_closed() {
        let v = std::sync::Arc::new(verifier());
        let metadata = signed(b"", "/call", 1000, [1; 16]);
        let winners = std::thread::scope(|scope| {
            let tasks: Vec<_> = (0..16)
                .map(|_| scope.spawn(|| v.verify(&metadata, "/call", b"", 1000).is_ok()))
                .collect();
            tasks
                .into_iter()
                .map(|task| usize::from(task.join().unwrap()))
                .sum::<usize>()
        });
        assert_eq!(winners, 1);
        {
            let mut cache = v.nonces.lock().unwrap();
            *cache = ReplayCache::default();
            for i in 0..NONCE_CAPACITY {
                cache.record((i as u128).to_le_bytes(), 1060, 1000).unwrap();
            }
        }
        let metadata = signed(b"", "/call", 1000, [255; 16]);
        assert_eq!(
            v.verify(&metadata, "/call", b"", 1000).unwrap_err().code(),
            tonic::Code::ResourceExhausted
        );
        assert_eq!(v.nonces.lock().unwrap().live.len(), NONCE_CAPACITY);
    }

    #[test]
    fn requests_are_bound_to_one_agent_audience() {
        let m = signed(b"payload", "/call", 1000, [7; 16]);
        assert!(verifier().verify(&m, "/call", b"payload", 1000).is_ok());
        let other = Verifier::new(
            SigningKey::from_bytes(&[42; 32]).unwrap().verifying_key(),
            "155a8aba-dfbb-4e56-a70a-2ad16a084b92",
        );
        assert!(other.verify(&m, "/call", b"payload", 1000).is_err());
        let mut missing = m.clone();
        missing.remove_bin("x-audience-sha256-bin");
        assert!(
            verifier()
                .verify(&missing, "/call", b"payload", 1000)
                .is_err()
        );
        let mut changed = m;
        changed.insert_bin(
            "x-audience-sha256-bin",
            MetadataValue::from_bytes(&Sha256::digest(b"155a8aba-dfbb-4e56-a70a-2ad16a084b92")),
        );
        assert!(other.verify(&changed, "/call", b"payload", 1000).is_err());
    }

    #[tokio::test]
    async fn invalid_or_expired_headers_never_poll_the_body_and_admission_is_bounded() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let v = Arc::new(verifier());
        for expired in [false, true] {
            let mut m = signed(
                b"{}",
                "/call",
                unix_time().unwrap() - if expired { 61 } else { 0 },
                [7; 16],
            );
            if !expired {
                m.insert_bin("x-signature-bin", MetadataValue::from_bytes(&[0; 64]));
            }
            let polls = Arc::new(AtomicUsize::new(0));
            let count = polls.clone();
            let body = Body::from_stream(futures_util::stream::once(async move {
                count.fetch_add(1, Ordering::SeqCst);
                Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"\0\0\0\0\x02{}"))
            }));
            let mut request = Request::builder().uri("/call").body(body).unwrap();
            *request.headers_mut() = m.into_headers();
            assert_eq!(
                authenticated(v.clone(), request).await.unwrap_err().code(),
                tonic::Code::Unauthenticated
            );
            assert_eq!(polls.load(Ordering::SeqCst), 0);
            assert_eq!(v.openings.available_permits(), 8);
        }
        let permits = v.openings.clone().acquire_many_owned(8).await.unwrap();
        let mut request = Request::builder().uri("/call").body(Body::empty()).unwrap();
        *request.headers_mut() =
            signed(b"{}", "/call", unix_time().unwrap(), [7; 16]).into_headers();
        assert_eq!(
            authenticated(v.clone(), request).await.unwrap_err().code(),
            tonic::Code::ResourceExhausted
        );
        drop(permits);
        let mut request = Request::builder().uri("/call").body(Body::empty()).unwrap();
        *request.headers_mut() =
            signed(b"{}", "/call", unix_time().unwrap(), [7; 16]).into_headers();
        assert!(authenticated(v.clone(), request).await.is_err());
        assert_eq!(v.openings.available_permits(), 8);
    }
    #[tokio::test]
    async fn fragmented_openings_preserve_following_frames_and_metadata() {
        let wire = Bytes::from_static(b"\0\0\0\0\x02{}\0\0\0\0\x01x");
        for width in 1..=wire.len() {
            let chunks = wire
                .chunks(width)
                .map(|part| Ok::<_, std::io::Error>(Bytes::copy_from_slice(part)))
                .collect::<Vec<_>>();
            let mut trailers = axum::http::HeaderMap::new();
            trailers.insert("x-test", "complete".parse().unwrap());
            let body = Body::new(
                Body::from_stream(futures_util::stream::iter(chunks))
                    .with_trailers(async move { Some(Ok(trailers)) }),
            );
            let mut request = Request::builder().uri("/call").body(body).unwrap();
            *request.headers_mut() =
                signed(b"{}", "/call", unix_time().unwrap(), [8; 16]).into_headers();
            request
                .headers_mut()
                .insert("grpc-timeout", "3S".parse().unwrap());
            let request = authenticated(std::sync::Arc::new(verifier()), request)
                .await
                .unwrap();
            assert_eq!(request.headers()["grpc-timeout"], "3S");
            let restored = request.into_body().collect().await.unwrap();
            assert_eq!(restored.trailers().unwrap()["x-test"], "complete");
            assert_eq!(restored.to_bytes(), wire);
        }
    }

    #[tokio::test]
    async fn next_message_may_share_the_last_opening_chunk() {
        let size = super::super::MAX_MESSAGE_BYTES;
        let payload = vec![42; size];
        let mut prefix = vec![0];
        prefix.extend_from_slice(&(size as u32).to_be_bytes());
        let next = b"\0\0\0\0\x01x";
        let chunks = [
            Bytes::from(prefix),
            Bytes::copy_from_slice(&payload[..size - 1]),
            Bytes::from([&[42][..], next].concat()),
        ];
        let body = Body::from_stream(futures_util::stream::iter(
            chunks.map(Ok::<_, std::io::Error>),
        ));
        let mut request = Request::builder().uri("/call").body(body).unwrap();
        *request.headers_mut() =
            signed(&payload, "/call", unix_time().unwrap(), [8; 16]).into_headers();
        let request = authenticated(std::sync::Arc::new(verifier()), request)
            .await
            .unwrap();
        let restored = request.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&restored[5..5 + size], payload);
        assert_eq!(&restored[5 + size..], next);
    }

    #[tokio::test(start_paused = true)]
    async fn busy_openings_queue_briefly_and_release_waiters_on_cancellation() {
        let v = std::sync::Arc::new(verifier());
        let held = v.openings.clone().acquire_many_owned(8).await.unwrap();
        let request = || {
            let body = Body::from(bytes::Bytes::from_static(b"\0\0\0\0\x02{}"));
            let mut request = Request::builder().uri("/call").body(body).unwrap();
            *request.headers_mut() =
                signed(b"{}", "/call", unix_time().unwrap(), [9; 16]).into_headers();
            authenticated(v.clone(), request)
        };
        let cancelled = tokio::spawn(request());
        let queued = tokio::spawn(request());
        tokio::task::yield_now().await;
        assert_eq!(v.waiting.available_permits(), 14);
        cancelled.abort();
        assert!(cancelled.await.unwrap_err().is_cancelled());
        let remaining = v.waiting.try_acquire_many(15).unwrap();
        assert_eq!(
            request().await.unwrap_err().code(),
            tonic::Code::ResourceExhausted
        );
        drop(remaining);
        drop(held);
        queued.await.unwrap().unwrap();
        assert_eq!(v.waiting.available_permits(), 16);
        assert_eq!(v.openings.available_permits(), 8);
    }

    #[tokio::test(start_paused = true)]
    async fn opening_timeout_oversize_and_cancellation_release_capacity() {
        use std::sync::Arc;
        let v = Arc::new(verifier());
        let request = |body| {
            let mut request = Request::builder().uri("/call").body(body).unwrap();
            *request.headers_mut() =
                signed(b"{}", "/call", unix_time().unwrap(), [8; 16]).into_headers();
            request
        };
        let pending = || {
            Body::from_stream(futures_util::stream::pending::<
                Result<bytes::Bytes, std::io::Error>,
            >())
        };
        let task = tokio::spawn(authenticated(v.clone(), request(pending())));
        tokio::task::yield_now().await;
        assert_eq!(v.openings.available_permits(), 7);
        tokio::time::advance(std::time::Duration::from_secs(11)).await;
        assert_eq!(
            task.await.unwrap().unwrap_err().code(),
            tonic::Code::DeadlineExceeded
        );
        assert_eq!(v.openings.available_permits(), 8);
        let task = tokio::spawn(authenticated(v.clone(), request(pending())));
        tokio::task::yield_now().await;
        assert_eq!(v.openings.available_permits(), 7);
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(v.openings.available_permits(), 8);
        let oversized = Body::from(vec![0; super::super::MAX_MESSAGE_BYTES + 6]);
        assert_eq!(
            authenticated(v.clone(), request(oversized))
                .await
                .unwrap_err()
                .code(),
            tonic::Code::ResourceExhausted
        );
        assert_eq!(v.openings.available_permits(), 8);
        let valid = Body::from(bytes::Bytes::from_static(b"\0\0\0\0\x02{}"));
        assert!(authenticated(v.clone(), request(valid)).await.is_ok());
        assert_eq!(v.openings.available_permits(), 8);
    }
}
