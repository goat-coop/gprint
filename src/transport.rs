//! Sans-I/O `#![no_std]` transport abstractions for TCP/byte streams.

use core::fmt;

/// Errors returned by [`ByteStream`] and [`TcpConnector`] implementations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    ConnectionFailed,
    ReadFailed,
    WriteFailed,
    Closed,
    InvalidAddress,
    TimedOut,
    Other(i32),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConnectionFailed => write!(f, "connection failed"),
            Self::ReadFailed => write!(f, "stream read failed"),
            Self::WriteFailed => write!(f, "stream write failed"),
            Self::Closed => write!(f, "stream closed"),
            Self::InvalidAddress => write!(f, "invalid host or port"),
            Self::TimedOut => write!(f, "operation timed out"),
            Self::Other(code) => write!(f, "transport error code {code}"),
        }
    }
}

/// Platform-agnostic synchronous byte stream used by proxy relays.
///
/// # Examples
///
/// ```
/// use gprint::transport::{ByteStream, TransportError};
///
/// struct EchoStream(Vec<u8>);
///
/// impl ByteStream for EchoStream {
///     fn read(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
///         let n = buf.len().min(self.0.len());
///         buf[..n].copy_from_slice(&self.0[..n]);
///         self.0.drain(..n);
///         Ok(n)
///     }
///     fn write_all(&mut self, data: &[u8]) -> Result<(), TransportError> {
///         self.0.extend_from_slice(data);
///         Ok(())
///     }
///     fn close(&mut self) -> Result<(), TransportError> {
///         self.0.clear();
///         Ok(())
///     }
/// }
///
/// let mut stream = EchoStream(Vec::new());
/// stream.write_all(b"ok").unwrap();
/// let mut buf = [0u8; 4];
/// let n = stream.read(&mut buf).unwrap();
/// assert_eq!(&buf[..n], b"ok");
/// ```
pub trait ByteStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, TransportError>;
    fn write_all(&mut self, data: &[u8]) -> Result<(), TransportError>;
    fn close(&mut self) -> Result<(), TransportError>;
}

/// Opens outbound TCP connections to LAN printers.
pub trait TcpConnector {
    type Stream: ByteStream;

    fn connect(&mut self, host: &str, port: u16) -> Result<Self::Stream, TransportError>;
}
