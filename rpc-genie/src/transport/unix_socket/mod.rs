#[cfg(test)]
mod test;
use std::sync::{Arc, Weak};

use tokio::net::{UnixListener, UnixStream};

use crate::{
    HandleRequest, IntoRequestHandler, SubServicesFromState, SubscribableStub,
    client::{self, ClientHandle},
    server,
    stream_handler,
};

/// Bind a Unix socket and start serving requests in the background.
///
/// The returned [`server::ServerHandle`] owns the server listener task. Dropping
/// it requests shutdown; use [`server::ServerHandle::stop`] to request shutdown
/// and wait for the listener task to exit, or `wait_until_stopped` to wait for
/// the listener task to stop on its own.
///
/// # Example
/// ```rust
/// use std::{sync::Arc, marker::PhantomData};
///
/// #[rpc_genie::service]
/// mod service {
///     pub struct Server<Stream> {}
///     pub struct Client<Stream> {}
/// }
///
/// const MAX_FRAME_SIZE: usize = 1024 * 1024;
///
/// #[tokio::main]
/// async fn main() {
///     std::fs::create_dir_all("/tmp/rpc-genie/tests/").unwrap();
///
///     let server_handle = rpc_genie::unix_socket::start_server(
///         "/tmp/rpc-genie/tests/unix_socket_start_server_doc_test.sock",
///         MAX_FRAME_SIZE,
///         Arc::new(service::Server {
///             _stream: PhantomData
///         })
///     )
///     .await
///     .unwrap();
///
///     server_handle.stop().await;
/// }
/// ```
pub async fn start_server<
    Server,
    RequestHandler,
    ClientStubArcHandle,
    ClientStubWeakHandle,
    SubServices,
>(
    socket_path: &str,
    max_frame_size: usize,
    server_state: Arc<Server>,
) -> Result<server::ServerHandle<Server, ClientStubArcHandle, UnixListener>, server::Error>
where
    Server: crate::Server<UnixStream, ClientStubArcHandle = ClientStubArcHandle>
        + IntoRequestHandler<RequestHandler, SubServices>,
    RequestHandler: HandleRequest<ClientStubWeakHandle>,
    ClientStubArcHandle: crate::Stub<Arc<stream_handler::Handle<UnixStream>>> + SubscribableStub,
    ClientStubWeakHandle: crate::Stub<Weak<stream_handler::Handle<UnixStream>>> + SubscribableStub,
    SubServices: SubServicesFromState<Server>,
{
    let listener = UnixListener::bind(socket_path).map_err(|err| server::Error::BindListener {
        addr: socket_path.to_string(),
        source: err,
    })?;
    
    server::start_server_with_listener::<
        UnixListener,
        UnixStream,
        Server,
        RequestHandler,
        ClientStubArcHandle,
        ClientStubWeakHandle,
        SubServices,
    >(listener, max_frame_size, server_state)
    .await
}

/// Connect to a Unix socket server and start the client request routine.
///
/// # Example
/// ```rust
/// use std::{sync::Arc, marker::PhantomData};
///
/// #[rpc_genie::service]
/// mod service {
///     pub struct Server<Stream> {}
///     pub struct Client<Stream> {}
/// }
///
/// const MAX_FRAME_SIZE: usize = 1024 * 1024;
///
/// #[tokio::main]
/// async fn main() {
///     let _result = rpc_genie::unix_socket::connect_client(
///         "/tmp/rpc-genie/tests/unix_socket_connect_client_doc_test.sock",
///         MAX_FRAME_SIZE,
///         Arc::new(service::Client {
///             _stream: PhantomData
///         })
///     ).await;
/// }
/// ```
pub async fn connect_client<
    Path,
    Client,
    RequestHandler,
    ServerStubArcHandle,
    ServerStubWeakHandle,
    SubServices,
>(
    socket_path: Path,
    max_frame_size: usize,
    client_state: Arc<Client>,
) -> Result<ClientHandle<ServerStubArcHandle, Client>, client::Error>
where
    Path: AsRef<std::path::Path> + Into<String>,
    Client: crate::Client<UnixStream, ServerStubArcHandle = ServerStubArcHandle>
        + IntoRequestHandler<RequestHandler, SubServices>,
    RequestHandler: HandleRequest<ServerStubWeakHandle>,
    ServerStubArcHandle: crate::Stub<Arc<stream_handler::Handle<UnixStream>>>,
    ServerStubWeakHandle: crate::Stub<Weak<stream_handler::Handle<UnixStream>>> + SubscribableStub,
    SubServices: SubServicesFromState<Client>,
{
    client::connect_client::<
        Path,
        UnixStream,
        Client,
        RequestHandler,
        ServerStubArcHandle,
        ServerStubWeakHandle,
        SubServices,
    >(socket_path, max_frame_size, client_state)
    .await
}
