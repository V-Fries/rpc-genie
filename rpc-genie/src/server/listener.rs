use std::{io, time::Duration};

use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};

pub trait Listener: Sized + Send + 'static {
    type Stream;

    fn accept(&self) -> impl Future<Output = Self::Stream> + Send;

    fn on_routine_end(self) -> impl Future<Output = ()> + Send;
}

impl Listener for UnixListener {
    type Stream = UnixStream;

    async fn accept(&self) -> UnixStream {
        loop {
            match self.accept().await {
                Ok((stream, _)) => return stream,
                Err(error) => handle_accept_error(error).await,
            }
        }
    }

    async fn on_routine_end(self) {
        let Ok(socket_addr) = self.local_addr() else {
            return;
        };
        let Some(path) = socket_addr.as_pathname() else {
            return;
        };

        if let Err(err) = std::fs::remove_file(path) {
            // TODO use a logging crate
            eprintln!("Error: Failed to delete unix socket file {path:?}: {err}")
        }
    }
}

impl Listener for TcpListener {
    type Stream = TcpStream;

    async fn accept(&self) -> TcpStream {
        loop {
            match self.accept().await {
                Ok((stream, _)) => return stream,
                Err(error) => handle_accept_error(error).await,
            }
        }
    }

    async fn on_routine_end(self) {}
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
