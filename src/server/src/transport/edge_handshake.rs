//! Inspect gRPC length prefixes before Tonic can reserve its command-sized buffer.
use axum::{body::Body, extract::Request};
use futures_util::StreamExt;

pub async fn limit(request: Request) -> Request {
    request.map(|body| {
        let mut frames = Handshake::default();
        Body::from_stream(body.into_data_stream().map(move |chunk| {
            let bytes = chunk?;
            frames.inspect(&bytes)?;
            Ok::<_, axum::Error>(bytes)
        }))
    })
}

#[derive(Default)]
struct Handshake {
    header: [u8; 5],
    filled: usize,
    remaining: usize,
    messages: u8,
}

impl Handshake {
    // Headers may cross HTTP/2 DATA boundaries. Never pass the final length byte
    // downstream until checked. Intake only polls message three after authentication.
    fn inspect(&mut self, mut bytes: &[u8]) -> Result<(), axum::Error> {
        while self.messages < 2 && !bytes.is_empty() {
            if self.remaining > 0 {
                let skip = bytes.len().min(self.remaining);
                self.remaining -= skip;
                bytes = &bytes[skip..];
                continue;
            }
            let take = bytes.len().min(5 - self.filled);
            self.header[self.filled..self.filled + take].copy_from_slice(&bytes[..take]);
            self.filled += take;
            bytes = &bytes[take..];
            if self.filled == 5 {
                let [compression, a, b, c, d] = self.header;
                let length = u32::from_be_bytes([a, b, c, d]);
                if compression != 0 || length > 64 * 1024 {
                    return Err(axum::Error::new(tonic::Status::resource_exhausted(
                        "Edge handshake requires uncompressed messages of at most 64 KiB.",
                    )));
                }
                self.remaining = length as usize;
                self.filled = 0;
                self.messages += 1;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_either_oversized_prefix_without_payload_even_when_fragmented() {
        for first in [false, true] {
            for split in 0..5 {
                let mut limit = Handshake::default();
                if first {
                    limit.inspect(&[0, 0, 0, 0, 3, 7]).unwrap();
                    limit.inspect(&[8, 9]).unwrap();
                }
                let header = [0, 0, 1, 0, 1];
                limit.inspect(&header[..split]).unwrap();
                assert!(limit.inspect(&header[split..]).is_err());
            }
        }
        assert!(Handshake::default().inspect(&[1, 0, 0, 0, 1]).is_err());
    }

    #[tokio::test]
    async fn two_handshakes_allow_large_command_frames_without_reencoding() {
        let mut bytes = vec![0, 0, 1, 0, 0];
        bytes.resize(65541, 0);
        bytes.extend([0, 0, 0, 0, 1, 1, 0, 0, 2, 0, 0]);
        bytes.resize(bytes.len() + 131072, 2);
        let req = Request::new(Body::from(bytes.clone()));
        let body = limit(req).await.into_body();
        assert_eq!(
            axum::body::to_bytes(body, bytes.len()).await.unwrap(),
            bytes
        );
    }
}
