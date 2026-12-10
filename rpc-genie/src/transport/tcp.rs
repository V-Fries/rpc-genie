use std::sync::{Arc, Weak};

use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};

use crate::{
    HandleRequest, IntoRequestHandler, SubServicesFromState, SubscribableStub,
    client::{self, ClientHandle},
    server,
    stream_handler,
};

/// Bind a TCP listener and start serving requests in the background.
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
///     let server_handle = rpc_genie::tcp::start_server(
///         "127.0.0.1:12345",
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
    addr: &str,
    max_frame_size: usize,
    server_state: Arc<Server>,
) -> Result<server::ServerHandle<Server, ClientStubArcHandle, TcpListener>, server::Error>
where
    Server: crate::Server<TcpStream, ClientStubArcHandle = ClientStubArcHandle>
        + IntoRequestHandler<RequestHandler, SubServices>,
    RequestHandler: HandleRequest<ClientStubWeakHandle>,
    ClientStubArcHandle: crate::Stub<Arc<stream_handler::Handle<TcpStream>>> + SubscribableStub,
    ClientStubWeakHandle: crate::Stub<Weak<stream_handler::Handle<TcpStream>>> + SubscribableStub,
    SubServices: SubServicesFromState<Server>,
{
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|err| server::Error::BindListener {
            addr: addr.to_string(),
            source: err,
        })?;

    server::start_server_with_listener::<
        TcpListener,
        TcpStream,
        Server,
        RequestHandler,
        ClientStubArcHandle,
        ClientStubWeakHandle,
        SubServices,
    >(listener, max_frame_size, server_state)
    .await
}

/// Connect to a TCP server and start the client request routine.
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
///     let _client_handle = rpc_genie::tcp::connect_client(
///         "127.0.0.1:12345",
///         MAX_FRAME_SIZE,
///         Arc::new(service::Client {
///             _stream: PhantomData
///         })
///     ).await;
/// }
/// ```
pub async fn connect_client<
    Addr,
    Client,
    RequestHandler,
    ServerStubArcHandle,
    ServerStubWeakHandle,
    SubServices,
>(
    addr: Addr,
    max_frame_size: usize,
    client_state: Arc<Client>,
) -> Result<ClientHandle<ServerStubArcHandle, Client>, client::Error>
where
    Addr: ToSocketAddrs + Into<String>,
    Client: crate::Client<TcpStream, ServerStubArcHandle = ServerStubArcHandle>
        + IntoRequestHandler<RequestHandler, SubServices>,
    RequestHandler: HandleRequest<ServerStubWeakHandle>,
    ServerStubArcHandle: crate::Stub<Arc<stream_handler::Handle<TcpStream>>>,
    ServerStubWeakHandle: crate::Stub<Weak<stream_handler::Handle<TcpStream>>> + SubscribableStub,
    SubServices: SubServicesFromState<Client>,
{
    client::connect_client::<
        Addr,
        TcpStream,
        Client,
        RequestHandler,
        ServerStubArcHandle,
        ServerStubWeakHandle,
        SubServices,
    >(addr, max_frame_size, client_state)
    .await
}
