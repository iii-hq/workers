//! Private, lockstep, one grant per stream. Big-endian fields; names are
//! u8-length native bytes. Status precedes every reply. Never send ancillary
//! data, host diagnostics, metadata identities or paths. No resynchronization.
use super::{DirectReader, MAX_BYTES, MAX_ENTRIES, NamespaceAuthority};
use std::io::{self, ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

mod nodes;
mod supervisor;
pub(crate) use supervisor::Control;
#[cfg(test)]
mod tests;

const LIST: u8 = 1;
const LOOKUP: u8 = 2;
const SIZE: u8 = 3;
const READ: u8 = 4;
const DEADLINE: Duration = Duration::from_secs(5);

pub(crate) struct Service<A> {
    socket: UnixStream,
    reader: DirectReader<A>,
}

pub(crate) struct Client(pub(crate) UnixStream);

pub(crate) fn pair<A: NamespaceAuthority>(
    reader: DirectReader<A>,
) -> io::Result<(Service<A>, Client)> {
    let (socket, peer) = UnixStream::pair()?;
    Ok((Service { socket, reader }, Client(peer)))
}

// Absolute deadline, not extended by short transfers. It bounds socket waits,
// not synchronous host FS I/O or authority acquisition.
struct Frame<'a> {
    socket: &'a UnixStream,
    until: Instant,
}
impl<'a> Frame<'a> {
    fn new(socket: &'a UnixStream) -> Self {
        Self {
            socket,
            until: Instant::now() + DEADLINE,
        }
    }
    fn remaining(&self) -> io::Result<Duration> {
        self.until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| ErrorKind::TimedOut.into())
    }
    fn field<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut field = [0; N];
        self.read_exact(&mut field)?;
        Ok(field)
    }
    fn name(&mut self) -> io::Result<Vec<u8>> {
        let [len] = self.field()?;
        if len == 0 {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut name = vec![0; usize::from(len)];
        self.read_exact(&mut name)?;
        Ok(name)
    }
}
impl Read for Frame<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.socket.set_read_timeout(Some(self.remaining()?))?;
        self.socket.read(buf)
    }
}
impl Write for Frame<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.socket.set_write_timeout(Some(self.remaining()?))?;
        self.socket.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

const ERRORS: [ErrorKind; 5] = [
    ErrorKind::NotFound,
    ErrorKind::PermissionDenied,
    ErrorKind::FileTooLarge,
    ErrorKind::OutOfMemory,
    ErrorKind::Other,
];
fn reply<T>(
    f: &mut Frame<'_>,
    result: io::Result<T>,
    body: impl FnOnce(&mut Frame<'_>, T) -> io::Result<()>,
) -> io::Result<()> {
    match result {
        Ok(v) => {
            f.write_all(&[0])?;
            body(f, v)
        }
        Err(e) => f.write_all(&[1 + ERRORS
            .iter()
            .position(|&k| k == e.kind())
            .unwrap_or(ERRORS.len() - 1) as u8]),
    }
}

/// Operations on an issuer-owned data namespace. No descriptor or path-opening method.
pub trait FlatRead {
    fn list(&mut self) -> io::Result<Vec<(u64, Vec<u8>)>>;
    fn lookup(&mut self, name: &[u8]) -> io::Result<(u64, u64)>;
    fn size(&mut self, node: u64) -> io::Result<u64>;
    fn bytes(&mut self, node: u64, offset: u64, count: u32) -> io::Result<Vec<u8>>;
}

impl<A: NamespaceAuthority> FlatRead for (nodes::Nodes, DirectReader<A>) {
    fn list(&mut self) -> io::Result<Vec<(u64, Vec<u8>)>> {
        self.0.list(&self.1)
    }
    fn lookup(&mut self, name: &[u8]) -> io::Result<(u64, u64)> {
        self.0.lookup(&self.1, name)
    }
    fn size(&mut self, node: u64) -> io::Result<u64> {
        self.0.size(&self.1, node)
    }
    fn bytes(&mut self, node: u64, offset: u64, count: u32) -> io::Result<Vec<u8>> {
        self.0.bytes(&self.1, node, offset, count)
    }
}

impl<A: NamespaceAuthority> Service<A> {
    pub(crate) fn serve(self) -> io::Result<()> {
        serve_flat_read(self.socket, (nodes::Nodes::default(), self.reader))
    }
}

/// Serve the existing read-only protocol on a privately supplied stream. The
/// caller owns enrollment and must interrupt and join this service on revoke.
pub fn serve_flat_read(socket: UnixStream, mut source: impl FlatRead) -> io::Result<()> {
    loop {
        // An idle peer holds only this bounded grant. The supervisor can
        // interrupt this blocking read without waiting for another request.
        socket.set_read_timeout(None)?;
        let mut op = [0];
        match (&socket).read_exact(&mut op) {
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => return Ok(()),
            other => other?,
        }
        let mut f = Frame::new(&socket);
        match op[0] {
            LIST => {
                let body = source.list().and_then(|entries| {
                    if entries.len() > MAX_ENTRIES {
                        return Err(ErrorKind::InvalidData.into());
                    }
                    let count = u16::try_from(entries.len()).map_err(|_| ErrorKind::InvalidData)?;
                    let mut body = count.to_be_bytes().to_vec();
                    for (node, name) in entries {
                        let len = u8::try_from(name.len()).map_err(|_| ErrorKind::InvalidData)?;
                        if len == 0 {
                            return Err(ErrorKind::InvalidData.into());
                        }
                        body.extend_from_slice(&node.to_be_bytes());
                        body.push(len);
                        body.extend_from_slice(&name);
                    }
                    Ok(body)
                });
                reply(&mut f, body, |f, body| f.write_all(&body))?;
            }
            LOOKUP => {
                let name = f.name()?;
                reply(&mut f, source.lookup(&name), |f, (node, size)| {
                    f.write_all(&node.to_be_bytes())?;
                    f.write_all(&size.to_be_bytes())
                })?;
            }
            SIZE => {
                let node = u64::from_be_bytes(f.field()?);
                reply(&mut f, source.size(node), |f, size| {
                    f.write_all(&size.to_be_bytes())
                })?;
            }
            READ => {
                let node = u64::from_be_bytes(f.field()?);
                let offset = u64::from_be_bytes(f.field()?);
                let count = u32::from_be_bytes(f.field()?);
                let result = source.bytes(node, offset, count).and_then(|data| {
                    let len = u32::try_from(data.len()).map_err(|_| ErrorKind::InvalidData)?;
                    if len > count || data.len() > MAX_BYTES {
                        return Err(ErrorKind::InvalidData.into());
                    }
                    Ok((len, data))
                });
                reply(&mut f, result, |f, (len, data)| {
                    f.write_all(&len.to_be_bytes())?;
                    f.write_all(&data)
                })?;
            }
            _ => return Err(ErrorKind::InvalidData.into()),
        }
    }
}

impl Client {
    fn exchange<T>(
        &mut self,
        request: &[u8],
        body: impl FnOnce(&mut Frame<'_>) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut frame = Frame::new(&self.0);
        let result = (|| {
            frame.write_all(request)?;
            match frame.field()? {
                [0] => Ok(Ok(body(&mut frame)?)),
                [status] => ERRORS
                    .get(usize::from(status - 1))
                    .map(|&k| Err(k.into()))
                    .ok_or_else(|| io::Error::from(ErrorKind::InvalidData)),
            }
        })();
        if result.is_err() {
            let _ = self.0.shutdown(Shutdown::Both);
        }
        result?
    }
    pub(crate) fn entries(&mut self) -> io::Result<Vec<(u64, Vec<u8>)>> {
        self.exchange(&[LIST], |f| {
            let count = usize::from(u16::from_be_bytes(f.field()?));
            if count > MAX_ENTRIES {
                return Err(ErrorKind::InvalidData.into());
            }
            (0..count)
                .map(|_| Ok((u64::from_be_bytes(f.field()?), f.name()?)))
                .collect()
        })
    }
    pub(crate) fn lookup(&mut self, name: &[u8]) -> io::Result<(u64, u64)> {
        if !super::eligible_name(name) {
            return Err(super::hidden());
        }
        let mut req = vec![LOOKUP, name.len() as u8];
        req.extend_from_slice(name);
        self.exchange(&req, |f| {
            Ok((
                u64::from_be_bytes(f.field()?),
                u64::from_be_bytes(f.field()?),
            ))
        })
    }
    pub(crate) fn size(&mut self, node: u64) -> io::Result<u64> {
        self.exchange(&[&[SIZE][..], &node.to_be_bytes()].concat(), |f| {
            Ok(u64::from_be_bytes(f.field()?))
        })
    }
    pub(crate) fn bytes(&mut self, node: u64, offset: u64, count: u32) -> io::Result<Vec<u8>> {
        self.exchange(
            &[
                &[READ][..],
                &node.to_be_bytes(),
                &offset.to_be_bytes(),
                &count.to_be_bytes(),
            ]
            .concat(),
            |f| {
                let len = u32::from_be_bytes(f.field()?);
                if len > count || len as usize > MAX_BYTES {
                    return Err(ErrorKind::InvalidData.into());
                }
                let mut data = vec![0; len as usize];
                f.read_exact(&mut data)?;
                Ok(data)
            },
        )
    }
    #[cfg(test)]
    pub(super) fn list(&mut self) -> io::Result<Vec<Vec<u8>>> {
        Ok(self.entries()?.into_iter().map(|(_, n)| n).collect())
    }
    #[cfg(test)]
    pub(super) fn read(&mut self, name: &[u8]) -> io::Result<Vec<u8>> {
        let (node, _) = self.lookup(name)?;
        self.bytes(node, 0, MAX_BYTES as u32)
    }
}
