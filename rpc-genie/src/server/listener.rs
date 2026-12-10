use std::{io, time::Duration};

use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};

pub trait Listener: Sized + Send + 'static {
    type Stream;
    type SocketAddr;

    fn bind(addr: &str) -> impl Future<Output = io::Result<Self>>;

    fn accept(&self) -> impl Future<Output = Self::Stream> + Send;

    fn on_routine_end(addr: Option<Self::SocketAddr>);

    fn local_addr(&self) -> io::Result<Self::SocketAddr>;
}

impl Listener for UnixListener {
    type Stream = UnixStream;
    type SocketAddr = tokio::net::unix::SocketAddr;

    async fn bind(path: &str) -> io::Result<Self> {
        Self::bind(path)
    }

    async fn accept(&self) -> UnixStream {
        loop {
            match self.accept().await {
                Ok((stream, _)) => return stream,
                Err(error) => handle_accept_error(error).await,
            }
        }
    }

    fn on_routine_end(path: Option<Self::SocketAddr>) {
        let Some(path) = path.and_then(|addr| addr.as_pathname().map(|p| p.to_owned())) else {
            return;
        };
        if let Err(err) = std::fs::remove_file(&path) {
            // TODO use a logging crate
            eprintln!("Error: Failed to delete unix socket file {path:?}: {err}")
        }
    }

    fn local_addr(&self) -> io::Result<Self::SocketAddr> {
        self.local_addr()
    }
}

impl Listener for TcpListener {
    type Stream = TcpStream;
    type SocketAddr = core::net::SocketAddr;

    async fn bind(addr: &str) -> io::Result<Self> {
        Self::bind(addr).await
    }

    async fn accept(&self) -> TcpStream {
        loop {
            match self.accept().await {
                Ok((stream, _)) => return stream,
                Err(error) => handle_accept_error(error).await,
            }
        }
    }

    fn on_routine_end(_addr: Option<Self::SocketAddr>) {}

    fn local_addr(&self) -> io::Result<Self::SocketAddr> {
        self.local_addr()
    }
}

async fn handle_accept_error(error: io::Error) {
    if matches!(
        error.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
    ) {
        return;
    }

    // TODO log error

    tokio::time::sleep(Duration::from_secs(1)).await;
}
