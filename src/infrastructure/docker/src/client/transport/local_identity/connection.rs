use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, recvmsg, sockopt,
};
use std::io::{self, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, ready};
use tokio::io::{AsyncRead, AsyncWrite, Interest, ReadBuf};
use tokio::net::UnixStream;

pub(super) fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

pub(super) fn object(path: &Path) -> io::Result<(u64, u64)> {
    let meta = std::fs::metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Responder {
    pub(super) pid: i32,
    executable: (u64, u64),
}

impl Responder {
    pub(super) fn verify(pid: i32) -> io::Result<Self> {
        let process = format!("/proc/{pid}");
        let executable = object(Path::new(&format!("{process}/exe")))?;
        if std::fs::read_link(format!("{process}/ns/mnt"))?
            != std::fs::read_link("/proc/self/ns/mnt")?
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
        {
            return Err(denied());
        }
        Ok(Self { pid, executable })
    }

    #[cfg(test)]
    pub(super) fn fixture(pid: i32) -> io::Result<Self> {
        if pid != std::process::id() as i32 {
            return Err(denied());
        }
        Ok(Self {
            pid,
            executable: object(Path::new("/proc/self/exe"))?,
        })
    }
}

pub(super) type Verify = fn(i32) -> io::Result<Responder>;

pub(super) struct Connection {
    stream: UnixStream,
    responder: Arc<OnceLock<Responder>>,
    verify: Verify,
}

impl Connection {
    pub(super) async fn connect(
        path: &Path,
        responder: Arc<OnceLock<Responder>>,
        verify: Verify,
    ) -> io::Result<Self> {
        let stream = UnixStream::connect(path).await?;
        sockopt::set_socket_passcred(&stream, true)?;
        Ok(Self {
            stream,
            responder,
            verify,
        })
    }

    // With systemd socket activation SO_PEERCRED describes the listener.
    // SCM_CREDENTIALS authenticates the writer of these exact HTTP bytes.
    fn receive(&self, bytes: &mut [u8]) -> io::Result<usize> {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let response = recvmsg(
            &self.stream,
            &mut [IoSliceMut::new(bytes)],
            &mut control,
            RecvFlags::CMSG_CLOEXEC,
        )?;
        if response.bytes == 0 {
            return Ok(0);
        }
        if response
            .flags
            .intersects(ReturnFlags::CTRUNC | ReturnFlags::TRUNC)
        {
            return Err(denied());
        }
        let mut messages = control.drain();
        let Some(RecvAncillaryMessage::ScmCredentials(sender)) = messages.next() else {
            return Err(denied());
        };
        let pid = sender.pid.as_raw_nonzero().get();
        if messages.next().is_some() {
            return Err(denied());
        }
        if let Some(prior) = self.responder.get() {
            if prior.pid != pid {
                return Err(denied());
            }
        } else {
            self.responder
                .set((self.verify)(pid)?)
                .map_err(|_| denied())?;
        }
        Ok(response.bytes)
    }
}

impl AsyncRead for Connection {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        loop {
            ready!(self.stream.poll_read_ready(cx))?;
            match self.stream.try_io(Interest::READABLE, || {
                self.receive(buf.initialize_unfilled())
            }) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                result => {
                    buf.advance(result?);
                    return Poll::Ready(Ok(()));
                }
            }
        }
    }
}

impl AsyncWrite for Connection {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
