mod subscribed_stubs;
pub use subscribed_stubs::SubscribedStubs;

use std::{hash::Hash, sync::Arc};

use tokio::sync::{RwLock, mpsc, oneshot};

use crate::{
    SubscribableStub,
    stream_handler::StreamId,
    topic::{TopicId, WeakFilteredTopic},
};

pub(super) struct Routine<Filter, Stub>
where
    Stub: SubscribableStub,
    Filter: Eq + Hash + Send + Sync + 'static,
{
    id: TopicId,
    subscribed_stubs: Arc<RwLock<SubscribedStubs<Stub>>>,
    filtered_topic_info: Option<FilteredTopicInfo<Filter, Stub>>,
}

pub(super) struct FilteredTopicInfo<Filter, Stub>
where
    Stub: SubscribableStub,
    Filter: Eq + Hash + Send + Sync + 'static,
{
    pub topics_weak_ref: WeakFilteredTopic<Filter, Stub>,
    pub filter: Filter,
}

pub(super) type RoutineCommandSender<Stub> = mpsc::Sender<RoutineCommand<Stub>>;
type RoutineCommandReceiver<Stub> = mpsc::Receiver<RoutineCommand<Stub>>;

type StubDiedNotificationOwnedSender = mpsc::UnboundedSender<StreamId>;
#[doc(hidden)]
pub type StubDiedNotificationSender = mpsc::WeakUnboundedSender<StreamId>;
type StubDiedNotificationReceiver = mpsc::UnboundedReceiver<StreamId>;

pub(super) enum RoutineCommand<Stub> {
    Subscribe {
        stub: Arc<Stub>,
        confirmation_sender: oneshot::Sender<()>,
    },
    Unsubscribe {
        stream_id: StreamId,
        confirmation_sender: oneshot::Sender<()>,
    },
}

impl<Filter, Stub> Routine<Filter, Stub>
where
    Stub: Send + Sync + SubscribableStub + 'static,
    Filter: Eq + Hash + Send + Sync + Clone + 'static,
{
    pub(super) async fn spawn(
        filtered_topic_info: Option<FilteredTopicInfo<Filter, Stub>>,
    ) -> (
        RoutineCommandSender<Stub>,
        Arc<RwLock<SubscribedStubs<Stub>>>,
    ) {
        let id = TopicId::next();

        let subscribed_stubs = Arc::new(RwLock::new(SubscribedStubs::new(id)));

        let (command_sender, command_receiver) = mpsc::channel(16);

        // Using unbounded channel because we need to be able to send message without awaiting (in
        // stream_handler::drop)
        let (stub_died_sender, stub_died_receiver) = mpsc::unbounded_channel();

        let subscribed_stubs_clone = Arc::clone(&subscribed_stubs);
        tokio::spawn(async move {
            Self {
                id,
                subscribed_stubs: subscribed_stubs_clone,
                filtered_topic_info,
            }
            .routine(command_receiver, stub_died_sender, stub_died_receiver)
            .await
        });

        (command_sender, subscribed_stubs)
    }

    async fn routine(
        mut self,
        mut command_receiver: RoutineCommandReceiver<Stub>,
        stub_died_sender: StubDiedNotificationOwnedSender,
        mut stub_died_receiver: StubDiedNotificationReceiver,
    ) {
        loop {
            tokio::select! {
                maybe_command = command_receiver.recv() => {
                    let Some(command) = maybe_command else {
                        break;
                    };

                    self.handle_command(command, &stub_died_sender).await
                }

                maybe_stream_id = stub_died_receiver.recv() => {
                    let stream_id = maybe_stream_id.expect(
                        "Topic routine owns stub_died_sender so this can never be None",
                    );

                     self.handle_stub_died(stream_id).await
                }
            }
        }
    }

    async fn handle_command(
        &mut self,
        command: RoutineCommand<Stub>,
        stub_died_sender: &StubDiedNotificationOwnedSender,
    ) {
        match command {
            RoutineCommand::Subscribe {
                stub,
                confirmation_sender,
            } => {
                self.handle_stub_subscribed(
                    stub,
                    stub_died_sender.downgrade(),
                    confirmation_sender,
                )
                .await;
            }

            RoutineCommand::Unsubscribe {
                stream_id,
                confirmation_sender,
            } => {
                self.handle_stub_unsubscribed(stream_id, confirmation_sender)
                    .await;
            }
        }
    }

    async fn handle_stub_subscribed(
        &mut self,
        stub: Arc<Stub>,
        stub_died_sender: StubDiedNotificationSender,
        subscription_confirmation_sender: oneshot::Sender<()>,
    ) {
        self.subscribed_stubs
            .write()
            .await
            .add(stub, self.id, stub_died_sender)
            .await;

        let _ = subscription_confirmation_sender.send(());
    }

    async fn handle_stub_unsubscribed(
        &mut self,
        stream_id: StreamId,
        subscription_confirmation_sender: oneshot::Sender<()>,
    ) {
        self.subscribed_stubs
            .write()
            .await
            .remove::<true>(stream_id, self.id);

        let _ = subscription_confirmation_sender.send(());

        self.schedule_topic_cleanup();
    }

    async fn handle_stub_died(&mut self, stream_id: StreamId) {
        self.subscribed_stubs
            .write()
            .await
            .remove::<false>(stream_id, self.id);

        self.schedule_topic_cleanup();
    }

    fn schedule_topic_cleanup(&self) {
        let Some(FilteredTopicInfo {
            topics_weak_ref,
            filter,
        }) = &self.filtered_topic_info
        else {
            return;
        };

        let topics_weak_ref = topics_weak_ref.clone();
        let filter = filter.clone();

        // Do not block the routine on the map lock: a subscriber can hold it while waiting
        // for the routine to process its subscribe command. (i.e. if the routine locks this we
        // could deadlock, so we spawn a sub task to handle this)
        tokio::spawn(async move {
            let Some(topics) = topics_weak_ref.upgrade() else {
                return;
            };

            let mut topics = topics.topics.lock().await;
            let Some(topic) = topics.get(&filter) else {
                return;
            };
            if topic.has_subscribers().await {
                return;
            }
            topics.remove(&filter);
        });
    }
}
