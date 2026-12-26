//! Linux identity proof for native Host file access. With socket activation
//! SO_PEERCRED describes the listener. SCM_CREDENTIALS on the reply identifies
//! the process that actually served this connection.
use super::{DockerEndpoint, DockerError};
use rustix::net::{
    AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags,
    SocketAddrUnix, SocketFlags, SocketType, connect, recvmsg, socket_with, sockopt,
};
use std::fs;
use std::io::{self, IoSliceMut, Write};
use std::mem::MaybeUninit;
use std::os::unix::{fs::MetadataExt, net::UnixStream};
use std::path::Path;
use std::time::Duration;

impl DockerEndpoint {
    /// Blocking, bounded probe. Compare this evidence before and after the
    /// filesystem read, in addition to the router's Engine ID checks.
    pub fn local_daemon_identity(&self) -> Result<impl Eq + use<>, DockerError> {
        let Self::Unix(path) = self else {
            return Err(DockerError::InvalidEndpoint("expected a Unix socket"));
        };
        probe(path).map_err(DockerError::ProtocolIo)
    }
}

fn object(path: &Path) -> io::Result<(u64, u64)> {
    let meta = fs::metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

fn probe(path: &Path) -> io::Result<impl Eq + use<>> {
    let identity = object(path)?;
    let socket = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )?;
    sockopt::set_socket_passcred(&socket, true)?;
    connect(&socket, &SocketAddrUnix::new(path)?)?;
    let mut stream = UnixStream::from(socket);
    stream.set_nonblocking(false)?;
    let timeout = Some(Duration::from_secs(2));
    stream.set_write_timeout(timeout)?;
    stream.set_read_timeout(timeout)?;
    // Only the status prefix is needed. The ordinary Docker HTTP client
    // cannot supply ancillary credentials for the bytes it receives.
    stream.write_all(b"HEAD /_ping HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut status = [0; 13];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let response = recvmsg(
        &stream,
        &mut [IoSliceMut::new(&mut status)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC | RecvFlags::WAITALL,
    )?;
    let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
    if response.bytes != status.len()
        || &status != b"HTTP/1.1 200 "
        || response
            .flags
            .intersects(ReturnFlags::CTRUNC | ReturnFlags::TRUNC)
    {
        return Err(denied());
    }
    let mut messages = control.drain();
    let Some(RecvAncillaryMessage::ScmCredentials(sender)) = messages.next() else {
        return Err(denied());
    };
    let pid = sender.pid.as_raw_nonzero();
    let process = format!("/proc/{pid}");
    let executable = object(Path::new(&format!("{process}/exe")))?;
    if messages.next().is_some()
        || fs::read_link(format!("{process}/ns/mnt"))? != fs::read_link("/proc/self/ns/mnt")?
        || ![
            "/usr/bin",
            "/usr/sbin",
            "/usr/local/bin",
            "/usr/local/sbin",
            "/bin",
            "/sbin",
        ]
        .iter()
        .any(|dir| object(&Path::new(dir).join("dockerd")).ok() == Some(executable))
        || object(path)? != identity
    {
        return Err(denied());
    }
    Ok((identity, pid, executable))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, os::unix::net::UnixListener};

    #[test]
    fn unrelated_socket_cannot_pass_by_replying_like_docker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unrelated.sock");
        let listener = UnixListener::bind(&path).unwrap();
        std::thread::scope(|scope| {
            let client = scope.spawn(|| probe(&path).is_ok());
            let (mut peer, _) = listener.accept().unwrap();
            let mut request = [0; 256];
            let n = peer.read(&mut request).unwrap();
            assert!(request[..n].starts_with(b"HEAD /_ping "));
            peer.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
            assert!(!client.join().unwrap());
        });
    }
}
