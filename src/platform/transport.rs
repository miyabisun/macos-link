//! Use the system TLS stack for wss. The locked tungstenite build has no TLS provider.
use macos_link::config::Endpoint;
use std::{
    ffi::{CString, c_char, c_void},
    io,
    pin::Pin,
    ptr::NonNull,
    task::{Context, Poll, ready},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
    sync::oneshot,
};
use tokio_tungstenite::tungstenite::Bytes;

pub(super) trait Transport: AsyncRead + AsyncWrite + Unpin {}
impl Transport for TcpStream {}
impl Transport for Tls {}

pub(super) async fn connect(target: &Endpoint) -> Result<Box<dyn Transport>, String> {
    if !target.secure {
        let stream = TcpStream::connect((target.host.as_str(), target.port))
            .await
            .map_err(|err| format!("TCP 接続に失敗しました（{err}）"))?;
        return Ok(Box::new(stream));
    }
    let host = CString::new(target.host.as_str()).map_err(|_| "ホスト名が不正です")?;
    let port = CString::new(target.port.to_string()).map_err(|_| "ポートが不正です")?;
    let (context, opened) = request();
    // SAFETY: The bridge copies both strings and completes once, even on creation failure.
    let raw = unsafe { macos_tls_open(host.as_ptr(), port.as_ptr(), context, complete) };
    let connection = NonNull::new(raw).ok_or("TLS 接続を開始できません")?;
    // Own the connection before yielding so a cancelled handshake closes it too.
    let stream = Tls {
        connection,
        reading: None,
        writing: None,
        buffer: Bytes::new(),
    };
    opened
        .await
        .map_err(|_| "TLS 接続が中断されました")?
        .map_err(|_| "TLS 接続に失敗しました")?;
    Ok(Box::new(stream))
}

type Callback = unsafe extern "C" fn(*mut c_void, *const u8, usize, bool);
#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn macos_tls_open(
        host: *const c_char,
        port: *const c_char,
        context: *mut c_void,
        done: Callback,
    ) -> *mut c_void;
    fn macos_tls_close(connection: *mut c_void);
    fn macos_tls_read(connection: *mut c_void, context: *mut c_void, done: Callback);
    fn macos_tls_write(
        connection: *mut c_void,
        data: *const u8,
        len: usize,
        context: *mut c_void,
        done: Callback,
    );
}

#[cfg(all(test, not(target_os = "macos")))]
mod mock;
#[cfg(all(test, not(target_os = "macos")))]
use mock::{macos_tls_close, macos_tls_open, macos_tls_read, macos_tls_write};

#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
async fn refused_tls_connection_fails_before_the_handshake_timeout() {
    // Obtain a free loopback port, then close it so macOS sends RST (ECONNREFUSED).
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    let target = Endpoint {
        host: "127.0.0.1".into(),
        port,
        secure: true,
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(5), connect(&target))
        .await
        .expect("TLS connection stuck waiting");
    assert!(result.is_err(), "refused connection reported ready");
}

type Completion = oneshot::Receiver<io::Result<Bytes>>;

// Each request owns its sender until completion, even if the stream is dropped.
unsafe extern "C" fn complete(context: *mut c_void, data: *const u8, len: usize, failed: bool) {
    // SAFETY: Each request hands over one Box and invokes this callback exactly once.
    let sender = unsafe { Box::from_raw(context.cast::<oneshot::Sender<io::Result<Bytes>>>()) };
    let result = if failed {
        Err(io::Error::other("TLS 通信に失敗しました"))
    } else if len == 0 {
        Ok(Bytes::new())
    } else {
        // SAFETY: The mapped dispatch data is contiguous and alive for the callback.
        Ok(Bytes::copy_from_slice(unsafe {
            std::slice::from_raw_parts(data, len)
        }))
    };
    let _ = sender.send(result);
}

fn request() -> (*mut c_void, Completion) {
    let (tx, rx) = oneshot::channel();
    (Box::into_raw(Box::new(tx)).cast(), rx)
}

struct Tls {
    connection: NonNull<c_void>,
    reading: Option<Completion>,
    writing: Option<Completion>,
    buffer: Bytes,
}

impl Drop for Tls {
    fn drop(&mut self) {
        // SAFETY: This stream is the sole owner of the retained connection.
        unsafe { macos_tls_close(self.connection.as_ptr()) };
    }
}

impl AsyncRead for Tls {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.buffer.is_empty() && buf.remaining() > 0 {
            let connection = self.connection;
            let rx = self.reading.get_or_insert_with(|| {
                let (context, rx) = request();
                // SAFETY: The live connection receives into owned dispatch data.
                unsafe { macos_tls_read(connection.as_ptr(), context, complete) };
                rx
            });
            let result = ready!(Pin::new(rx).poll(cx));
            self.reading = None;
            self.buffer = result.map_err(io::Error::other)??;
        }
        let count = buf.remaining().min(self.buffer.len());
        buf.put_slice(&self.buffer.split_to(count));
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Tls {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        ready!(self.as_mut().poll_flush(cx))?;
        let (context, rx) = request();
        // SAFETY: The bridge copies data before returning and completes the request once.
        unsafe {
            macos_tls_write(
                self.connection.as_ptr(),
                data.as_ptr(),
                data.len(),
                context,
                complete,
            );
        }
        self.writing = Some(rx);
        Poll::Ready(Ok(data.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if let Some(rx) = &mut self.writing {
            let result = ready!(Pin::new(rx).poll(cx));
            self.writing = None;
            result.map_err(io::Error::other)??;
        }
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.poll_flush(cx)
    }
}
