use rpc_genie::SendSingleRequest as _;

#[rpc_genie::service]
mod messaging {
    use rpc_genie::SendSingleRequest as _;

    pub struct Server<Stream> {
        pub channels: FilteredTopic<String>,
    }

    impl<Stream> Server<Stream> {
        #[remote_method]
        pub async fn subscribe(&self, channel: String, client: ClientStub) {
            self.channels
                .subscribe(channel, std::sync::Arc::clone(client))
                .await;
        }

        #[remote_method]
        pub async fn unsubscribe(&self, channel: String, client: ClientStub) {
            self.channels.unsubscribe(&channel, client).await;
        }

        #[remote_method]
        pub async fn publish(&self, channel: String, message: String) {
            self.channels
                .for_each(&channel, async |client| {
                    client
                        .deliver(channel.clone(), message.clone())
                        .notify()
                        .await
                        .unwrap();
                })
                .await;
        }
    }

    pub struct Client<Stream> {
        pub messages: std::sync::Mutex<Vec<String>>,
    }

    impl<Stream> Client<Stream> {
        #[remote_method]
        fn deliver(&self, channel: String, message: String) {
            self.messages
                .lock()
                .unwrap()
                .push(format!("{channel}: {message}"));
        }
    }
}

const MAX_FRAME_SIZE: usize = 1024;

#[tokio::test]
async fn filtered_topic_delivers_messages_only_to_subscribers_of_that_channel() {
    use messaging::ServerStub as _;
    use std::{sync::Arc, time::Duration};
    use tokio::time::{sleep, timeout};

    let server_handle = rpc_genie::tcp::start_server(
        "127.0.0.1:51236",
        MAX_FRAME_SIZE,
        Arc::new(messaging::Server {
            channels: rpc_genie::FilteredTopic::new(),
        }),
    )
    .await
    .unwrap();

    async fn connect() -> messaging::ClientHandle<tokio::net::TcpStream> {
        use std::sync::Arc;

        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            loop {
                if let Ok(handle) = rpc_genie::tcp::connect_client(
                    "127.0.0.1:51236",
                    MAX_FRAME_SIZE,
                    Arc::new(messaging::Client {
                        messages: std::sync::Mutex::new(Vec::new()),
                        _stream: std::marker::PhantomData,
                    }),
                )
                .await
                {
                    return handle;
                }
            }
        })
        .await
        .expect("client failed to connect")
    }

    let general_client = connect().await;
    let sports_client = connect().await;

    general_client
        .subscribe("general".to_owned())
        .call()
        .await
        .unwrap();
    sports_client
        .subscribe("sports".to_owned())
        .call()
        .await
        .unwrap();

    general_client
        .publish("general".to_owned(), "hello".to_owned())
        .call()
        .await
        .unwrap();
    general_client
        .publish("sports".to_owned(), "score".to_owned())
        .call()
        .await
        .unwrap();

    timeout(Duration::from_secs(1), async {
        loop {
            let general_messages = general_client.state.messages.lock().unwrap().clone();
            let sports_messages = sports_client.state.messages.lock().unwrap().clone();
            if general_messages == ["general: hello"] && sports_messages == ["sports: score"] {
                break;
            }
        }
    })
    .await
    .expect("clients did not receive their channel messages");

    general_client
        .unsubscribe("general".to_owned())
        .call()
        .await
        .unwrap();
    general_client
        .publish("general".to_owned(), "after unsubscribe".to_owned())
        .call()
        .await
        .unwrap();
    sleep(Duration::from_millis(50)).await;

    assert_eq!(
        *general_client.state.messages.lock().unwrap(),
        ["general: hello"]
    );

    server_handle.stop().await;
}
