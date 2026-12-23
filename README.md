# rpc-genie

This crate is currently is final stages of testing before publishing version 0.1.0 to crates.io.

## Typed bidirectional RPC over TCP or Unix sockets

## Usage:

- Define a service with the [`service`] macro
- Use [`tcp`]/[`unix_socket`] to start the server and connect the clients

## Example:

```rust
# mod services {
#[rpc_genie::service]
pub mod app {
    use rpc_genie::SendSingleRequest as _;

    // Define other services to include in the current service
    sub_services! {
        // Can have any number of sub services
        pub counter: super::counter,
        pub message_publisher: super::message_publisher,
    }

    pub struct Server<Stream> {
        // Server will have one field per sub_services added automatically
        pub server_name: String,
    }

    impl<Stream> Server<Stream> {
        // The #[remote_method] attribute marks this method as being callable from the
        // client
        #[remote_method]
        pub fn get_server_name(&self) -> String {
            self.server_name.clone()
        }

        #[remote_method]
        pub async fn foo(client_stub: ClientStub) {
            // When an argument has the type ClientStub, it allows to call remote methods
            // on the client.
            assert_eq!(6, client_stub.add(4, 2).call().await.unwrap());

            // sub services can also be accessed through the stub
            client_stub.message_publisher.print("foo".to_owned()).notify().await.unwrap();
        }
    }

    pub struct Client<Stream> {
        // Client will have one field per sub_services added automatically
    }

    impl<Stream> Client<Stream> {
        // Clients can also have methods with #[remote_method], making the method callable
        // from the server
        #[remote_method]
        pub fn add(a: u32, b: u32) -> u32 {
            a + b
        }

        #[remote_method]
        pub async fn bar(server_stub: ServerStub) {
            // The client can also get a stub to the server as an argument to a remote
            // method
            let _server_name = server_stub.get_server_name().call().await.unwrap();
            server_stub
                .counter
                .subscribe()
                .call()
                .await
                .unwrap();
            server_stub.counter.increment().call().await.unwrap();
            server_stub.counter.unsubscribe().call().await.unwrap();
            server_stub
                .message_publisher
                .subscribe("news".to_owned())
                .call()
                .await
                .unwrap();
            server_stub
                .message_publisher
                .publish("news".to_owned(), "bar".to_owned())
                .notify()
                .await
                .unwrap();
        }
    }
}

#[rpc_genie::service]
pub mod counter {
    use std::sync::Arc;
    use rpc_genie::SendSingleRequest as _;

    pub struct Server<Stream> {
        // Topic stores subscribers and makes it possible to call remote methods on all
        // subscribed stubs
        pub updates: Topic,
        pub value: std::sync::atomic::AtomicU64,
    }

    impl<Stream> Server<Stream> {
        #[remote_method]
        pub async fn subscribe(&self, client_stub: ClientStub) {
            self.updates.subscribe(Arc::clone(client_stub)).await
        }

        #[remote_method]
        pub async fn unsubscribe(&self, client_stub: ClientStub) {
            self.updates.unsubscribe(client_stub).await
        }

        #[remote_method]
        pub async fn increment(&self) {
            let value = self
                .value
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                + 1;
            self.updates
                .for_each(async |client_stub| {
                    client_stub.update(value).notify().await.unwrap()
                })
                .await
        }
    }

    pub struct Client<Stream> {
        pub value: std::sync::atomic::AtomicU64,
    }

    impl<Stream> Client<Stream> {
        #[remote_method]
        pub fn update(&self, value: u64) {
            self.value
                .fetch_max(value, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

#[rpc_genie::service]
pub mod message_publisher {
    use std::sync::Arc;
    use rpc_genie::SendSingleRequest as _;

    pub struct Server<Stream> {
        // FilteredTopic is a map of topic in which subscriptions and messages are filtered
        // with their key
        pub channels: FilteredTopic<String>,
    }

    impl<Stream> Server<Stream> {
        #[remote_method]
        pub async fn subscribe(&self, channel: String, client_stub: ClientStub) {
            self.channels
                .subscribe(channel, Arc::clone(client_stub))
                .await
        }

        #[remote_method]
        pub async fn unsubscribe(&self, channel: String, client_stub: ClientStub) {
            self.channels.unsubscribe(&channel, client_stub).await
        }

        #[remote_method]
        pub async fn publish(&self, channel: String, msg: String) {
            // Only clients subscribed to this channel receive the message.
            self.channels
                .for_each(&channel, async |client_stub| {
                    client_stub.print(msg.clone()).notify().await.unwrap()
                })
                .await
        }
    }

    pub struct Client<Stream> {}

    impl<Stream> Client<Stream> {
        #[remote_method]
        pub fn print(msg: String) {
            println!("{msg}")
        }
    }
}
# }

use rpc_genie::{FilteredTopic, SendSingleRequest as _, Topic};
use std::{sync::Arc, marker::PhantomData};
# use services::*;
use app::{ServerStub as _, ClientStub as _};
use counter::{ServerStub as _, ClientStub as _};
use message_publisher::{ServerStub as _, ClientStub as _};

const MAX_FRAME_SIZE: usize = 1024 * 1024;
const ADDR: &str = "127.0.0.1:45864";

#[tokio::main]
async fn main() {
    let server_handle = rpc_genie::tcp::start_server(
        ADDR,
        MAX_FRAME_SIZE,
        Arc::new(app::Server {
            server_name: "server".to_string(),
            // Here we see that the sub services state are added to the parent service
            // state
            counter: Arc::new(counter::Server {
                updates: Topic::new().await,
                value: std::sync::atomic::AtomicU64::new(0),
            }),
            message_publisher: Arc::new(message_publisher::Server {
                channels: FilteredTopic::new(),
            }),
        }),
    )
    .await
    .unwrap();

    async fn connect_client() -> app::ClientHandle<tokio::net::TcpStream> {
        rpc_genie::tcp::connect_client(
            ADDR,
            MAX_FRAME_SIZE,
            Arc::new(app::Client {
                counter: Arc::new(counter::Client {
                    value: std::sync::atomic::AtomicU64::new(0),
                    _stream: PhantomData,
                }),
                message_publisher: Arc::new(message_publisher::Client {
                    _stream: PhantomData,
                }),
            }),
        )
        .await
        .unwrap()
    }

    let client_a = connect_client().await;
    let client_b = connect_client().await;

    // Calling a remote method and use its returned value.
    let server_name = client_a.get_server_name().call().await.unwrap();
    println!("connected to {server_name}");

    // The server can also call every connected client directly.
    server_handle
        .for_each_client(async |client| {
            client
                .message_publisher()
                .print("hello everyone".to_owned())
                .call()
                .await
                .unwrap()
        })
        .await;

    // Both clients subscribe to the counter, so one increment sends an update to each.
    client_a.counter().subscribe().call().await.unwrap();
    client_b.counter().subscribe().call().await.unwrap();
    client_a.counter().increment().call().await.unwrap();

    // Unsubscribe each client from future counter updates.
    client_a.counter().unsubscribe().call().await.unwrap();
    client_b.counter().unsubscribe().call().await.unwrap();

    // Each client joins a different channel. Each publish reaches only its channel's subscriber.
    client_a
        .message_publisher()
        .subscribe("news".to_owned())
        .call()
        .await
        .unwrap();
    client_b
        .message_publisher()
        .subscribe("sports".to_owned())
        .call()
        .await
        .unwrap();
    client_a
        .message_publisher()
        .publish("news".to_owned(), "hello".to_owned())
        .call()
        .await
        .unwrap();
    client_b
        .message_publisher()
        .publish("sports".to_owned(), "score update".to_owned())
        .call()
        .await
        .unwrap();

    server_handle.stop().await;
}
```

## Planned features:

- Logging (will probably use the [tracing](https://docs.rs/tracing/latest/tracing/) crate)
- On connect and on disconnect events
- Request time-out
- Client auto-reconnect on error
- Request encryption (for now, use something like wireguard if you transfer data over the net)

## Limitations:

- Still in early development, breaking changes may often occur
