//! In-memory wall-clock timings, complementary to the loopback fleet fixture.
use std::{
    hint::black_box,
    sync::{Arc, mpsc},
    time::Instant,
};

use citadel_agent_auth::{SIGNATURE_LEN, SigningKey, VerifyingKey};
use rustls::{
    ClientConfig, ClientConnection, Connection, RootCertStore, ServerConfig, ServerConnection,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};

use super::super::test_tls;

#[test]
#[ignore = "release performance probe, run alone with OpenSSL and hybrid TLS"]
fn pqc_costs() {
    assert_eq!(std::env::var("CITADEL_TEST_HYBRID_TLS").as_deref(), Ok("1"));
    test_tls::install_provider();
    let (client, server) = configs();
    let core = SigningKey::from_bytes(&[1; 32]).unwrap();
    let agent = SigningKey::from_bytes(&[2; 32]).unwrap();
    let core_public = core.verifying_key();
    let agent_public = agent.verifying_key();
    let direct = citadel_agent_auth::direct_request(
        &[3; 32],
        &[4; 8],
        &[5; 16],
        "/citadel.platforms.v1.PlatformService/GetPlatformInfo",
        &[6; 32],
    );
    let edge = citadel_agent_auth::edge_challenge(1, &[7; 32], &[8; 32]);
    let mut direct_sig = [0; SIGNATURE_LEN];
    core.sign_into(&direct, &mut direct_sig).unwrap();
    let edge_sig = agent.sign(&edge).unwrap();
    for workers in [1, 4] {
        measure("signing_key_load", workers, 256, || {
            black_box(SigningKey::from_bytes(black_box(&[1; 32])).unwrap());
        });
        measure("verifying_key_load", workers, 512, || {
            black_box(VerifyingKey::from_bytes(core_public.as_bytes()).unwrap());
        });
        measure("direct_sign", workers, 256, || {
            let mut signature = [0; SIGNATURE_LEN];
            core.sign_into(&direct, &mut signature).unwrap();
            black_box(&signature);
        });
        measure("direct_verify", workers, 512, || {
            core_public.verify(&direct, &direct_sig).unwrap();
        });
        measure("edge_sign", workers, 256, || {
            black_box(agent.sign(&edge).unwrap());
        });
        measure("edge_verify", workers, 512, || {
            agent_public.verify(&edge, &edge_sig).unwrap();
        });
        measure("bound_mutual_proof", workers, 256, || {
            let opening = citadel_agent_auth::direct_session(&[3; 32], &[4; 32], &[5; 32]);
            let proof = core.sign(&opening).unwrap();
            let expected = citadel_agent_auth::acceptance(&opening, &proof);

            // Only the signatures cross the wire. The Agent rebuilds both transcripts.
            let received = citadel_agent_auth::direct_session(&[3; 32], &[4; 32], &[5; 32]);
            core_public.verify(&received, &proof).unwrap();
            let reply = agent
                .sign(&citadel_agent_auth::acceptance(&received, &proof))
                .unwrap();
            agent_public.verify(&expected, &reply).unwrap();
        });
        measure("full_hybrid_tls", workers, 256, || {
            handshake(&client, &server)
        });
    }
}

fn measure(operation: &str, workers: usize, iterations: usize, work: impl Fn() + Sync) {
    let mut samples = Vec::with_capacity(workers * iterations);
    let elapsed = std::thread::scope(|scope| {
        let (ready, waiting) = mpsc::channel();
        let work = &work;
        let threads: Vec<_> = (0..workers)
            .map(|_| {
                let ready = ready.clone();
                scope.spawn(move || {
                    let mut times = Vec::with_capacity(iterations);
                    for _ in 0..8 {
                        work();
                    }
                    let (start, wait) = mpsc::channel();
                    ready.send(start).unwrap();
                    drop(ready);
                    wait.recv().unwrap();
                    let first = Instant::now();
                    for _ in 0..iterations {
                        let start = Instant::now();
                        work();
                        times.push(start.elapsed().as_nanos());
                    }
                    (first, Instant::now(), times)
                })
            })
            .collect();
        // A failed warmup closes its sender instead of stranding peers at a barrier.
        drop(ready);
        let starts: Vec<_> = waiting.into_iter().collect();
        assert_eq!(starts.len(), workers);
        for start in starts {
            start.send(()).unwrap();
        }
        let (start, end) = threads
            .into_iter()
            .map(|thread| {
                let (first, last, times) = thread.join().unwrap();
                samples.extend(times);
                (first, last)
            })
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
            .unwrap();
        end - start
    });
    samples.sort_unstable();
    let percentile = |p: usize| samples[(p * samples.len()).div_ceil(100) - 1] as f64 / 1000.;
    println!(
        "PQC {}",
        serde_json::json!({
            "operation":operation, "workers":workers, "samples":samples.len(),
            "p50_us":percentile(50), "p95_us":percentile(95), "p99_us":percentile(99),
            "ops_per_second":samples.len() as f64 / elapsed.as_secs_f64(),
        })
    );
}

fn configs() -> (Arc<ClientConfig>, Arc<ServerConfig>) {
    let fixture = test_tls::Certificates::new();
    let cert = CertificateDer::from_pem_file(fixture.0.join("cert.pem")).unwrap();
    let key = PrivateKeyDer::from_pem_file(fixture.0.join("key.pem")).unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(cert.clone()).unwrap();
    let provider = citadel_tls::ensure_provider().unwrap();
    let mut client = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    client.resumption = rustls::client::Resumption::disabled();
    client.alpn_protocols = vec![b"h2".to_vec()];
    let mut server = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
    server.send_tls13_tickets = 0;
    server.alpn_protocols = client.alpn_protocols.clone();
    (Arc::new(client), Arc::new(server))
}

fn handshake(client: &Arc<ClientConfig>, server: &Arc<ServerConfig>) {
    let mut client = Connection::Client(
        ClientConnection::new(client.clone(), "localhost".try_into().unwrap()).unwrap(),
    );
    let mut server = Connection::Server(ServerConnection::new(server.clone()).unwrap());
    let mut wire = Vec::with_capacity(8192);
    for _ in 0..8 {
        if !client.is_handshaking() && !server.is_handshaking() {
            break;
        }
        transfer(&mut client, &mut server, &mut wire);
        transfer(&mut server, &mut client, &mut wire);
    }
    assert!(!client.is_handshaking() && !server.is_handshaking());
    assert_eq!(client.handshake_kind(), Some(rustls::HandshakeKind::Full));
    assert_eq!(
        client.protocol_version(),
        Some(rustls::ProtocolVersion::TLSv1_3)
    );
    assert_eq!(client.alpn_protocol(), Some(b"h2".as_slice()));
    assert_eq!(
        client.negotiated_key_exchange_group().unwrap().name(),
        rustls::NamedGroup::X25519MLKEM768
    );
}

fn transfer(from: &mut Connection, to: &mut Connection, wire: &mut Vec<u8>) {
    wire.clear();
    while from.wants_write() {
        assert!(from.write_tls(wire).unwrap() > 0);
    }
    let mut input = wire.as_slice();
    while !input.is_empty() {
        assert!(to.read_tls(&mut input).unwrap() > 0);
        to.process_new_packets().unwrap();
    }
}
