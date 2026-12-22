mod topic_id;
pub use topic_id::TopicId;

mod routine;
pub use routine::StubDiedNotificationSender;

use futures::{StreamExt, stream::FuturesUnordered};

use std::{
    collections::{HashMap, hash_map::Entry},
    hash::Hash,
    sync::{Arc, Weak},
};

use tokio::sync::{Mutex, RwLock, oneshot};

use crate::{
    SubscribableStub,
    topic::routine::{
        FilteredTopicInfo, Routine, RoutineCommand, RoutineCommandSender, SubscribedStubs,
    },
};

#[cfg(test)]
mod test;

/// A set of subscribed client stubs for broadcasting messages.
///
/// A topic removes subscriptions automatically when a stub's connection dies.
///
/// # Example:
/// ```rust
/// #[rpc_genie::service]
/// mod message_publisher {
///     use std::sync::Arc;
///     use rpc_genie::SendSingleRequest as _;
///
///     pub struct Server<Stream> {
///         topic: Topic,
///     }
///
///     impl<Stream> Server<Stream> {
///         #[remote_method]
///         pub async fn subscribe(&self, client_stub: ClientStub) {
///             self.topic.subscribe(Arc::clone(client_stub)).await
///         }
///
///         #[remote_method]
///         pub async fn unsubscribe(&self, client_stub: ClientStub) {
///             self.topic.unsubscribe(client_stub).await
///         }
///
///         #[remote_method]
///         pub async fn publish(&self, msg: String) {
///             self.topic.for_each(async |client_stub| {
///                 client_stub.print(msg.clone()).notify().await.unwrap()
///             }).await
///         }
///     }
///
///     pub struct Client<Stream> {}
///
///     impl<Stream> Client<Stream> {
///         // Clients can also have methods with #[remote_method], making the method callable
///         // from the server
///         #[remote_method]
///         pub fn print(msg: String) {
///             println!("{msg}")
///         }
///     }
/// }
/// ```
///
/// Cloning a topic creates another handle to the same topic. Both values share the same
/// subscriptions and command routine; cloning does not create a new topic.
pub struct Topic<Stub>
where
    Stub: SubscribableStub,
{
    subscribed_stubs: Arc<RwLock<SubscribedStubs<Stub>>>,
    routine_command_sender: RoutineCommandSender<Stub>,
}

impl<Stub> Clone for Topic<Stub>
where
    Stub: SubscribableStub,
{
    fn clone(&self) -> Self {
        Self {
            subscribed_stubs: self.subscribed_stubs.clone(),
            routine_command_sender: self.routine_command_sender.clone(),
        }
    }
}

/// A set of subscriber groups, where each group is selected by an exact filter value.
/// Subscribers to one filter receive only callbacks dispatched with that same filter.
///
/// ```rust
/// use rpc_genie::FilteredTopic;
/// use std::sync::{Arc, atomic::{AtomicU8, Ordering}};
///
/// # async fn example<Stub>(stub: std::sync::Arc<Stub>)
/// # where Stub: rpc_genie::SubscribableStub + Send + Sync + 'static {
///
/// let count = Arc::new(AtomicU8::new(0));
/// let count_clone = Arc::clone(&count);
/// let mut lambda = async |_| { count_clone.fetch_add(1, Ordering::Relaxed); };
///
/// let topic: FilteredTopic<String, Stub> = FilteredTopic::new();
/// let filter = "news".to_owned();
/// topic.subscribe(filter.clone(), stub).await;
/// topic.for_each(&filter, &mut lambda).await;
/// topic.for_each(&"sports".to_owned(), lambda).await; // no subscribers so lambda is not called
///
/// assert_eq!(count.load(Ordering::Relaxed), 1);
/// # }
/// ```
///
/// Cloning a filtered topic creates another handle to the same filtered topic. Both values share
/// the same subscriptions and command routine; cloning does not create a new filtered topic.
pub struct FilteredTopic<Filter, Stub>
where
    Stub: SubscribableStub,
    Filter: Eq + Hash + Send + Sync + 'static,
{
    topics: Arc<Mutex<HashMap<Filter, Topic<Stub>>>>,
}

impl<Filter, Stub> Clone for FilteredTopic<Filter, Stub>
where
    Stub: SubscribableStub,
    Filter: Eq + Hash + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            topics: Arc::clone(&self.topics),
        }
    }
}

struct WeakFilteredTopic<Filter, Stub>
where
    Stub: SubscribableStub,
    Filter: Eq + Hash + Send + Sync + 'static,
{
    topics: Weak<Mutex<HashMap<Filter, Topic<Stub>>>>,
}

impl<Filter, Stub> core::clone::Clone for WeakFilteredTopic<Filter, Stub>
where
    Stub: SubscribableStub,
    Filter: Eq + Hash + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            topics: self.topics.clone(),
        }
    }
}

impl<Filter, Stub> WeakFilteredTopic<Filter, Stub>
where
    Stub: Send + Sync + SubscribableStub + 'static,
    Filter: Eq + Hash + Send + Sync + Clone + 'static,
{
    fn upgrade(&self) -> Option<FilteredTopic<Filter, Stub>> {
        Some(FilteredTopic {
            topics: self.topics.upgrade()?,
        })
    }
}

impl<Filter, Stub> Default for FilteredTopic<Filter, Stub>
where
    Stub: Send + Sync + SubscribableStub + 'static,
    Filter: Eq + Hash + Send + Sync + Clone + 'static,
{
    fn default() -> Self {
        Self {
            topics: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl<Filter, Stub> FilteredTopic<Filter, Stub>
where
    Stub: Send + Sync + SubscribableStub + 'static,
    Filter: Eq + Hash + Send + Sync + Clone + 'static,
{
    /// Create an empty filtered topic.
    pub fn new() -> Self {
        Self::default()
    }

    fn downgrade(&self) -> WeakFilteredTopic<Filter, Stub> {
        WeakFilteredTopic {
            topics: Arc::downgrade(&self.topics),
        }
    }

    /// Subscribe a client stub to the group identified by `filter`.
    pub async fn subscribe(&self, filter: Filter, stub: Arc<Stub>) {
        // Keep the map locked until the topic routine confirms the subscription. Cleanup
        // also needs this lock, so it cannot remove an empty topic between lookup and add.
        match self.topics.lock().await.entry(filter) {
            Entry::Occupied(entry) => entry.get().subscribe(stub).await,
            Entry::Vacant(entry) => {
                let topic = Topic::new_with_filtered_topic_info(Some(FilteredTopicInfo {
                    topics_weak_ref: self.downgrade(),
                    filter: entry.key().clone(),
                }))
                .await;
                topic.subscribe(stub).await;
                entry.insert(topic);
            }
        }
    }

    /// Remove a client stub from the group identified by `filter`.
    pub async fn unsubscribe(&self, filter: &Filter, stub: &Arc<Stub>) {
        let Some(topic) = self.topics.lock().await.get(filter).cloned() else {
            return;
        };

        topic.unsubscribe(stub).await;
        // The topic routine will use the callback given on topic creation to remove the
        // topic from our hashmap if no subscribers are left
    }

    /// Invoke a callback concurrently for each subscriber to `filter`.
    pub async fn for_each<CallbackFuture>(
        &self,
        filter: &Filter,
        callback: impl FnMut(Arc<Stub>) -> CallbackFuture,
    ) where
        CallbackFuture: Future<Output = ()>,
    {
        let Some(topic) = self.topics.lock().await.get(filter).cloned() else {
            return;
        };

        topic.for_each(callback).await
    }

    /// Invoke a callback concurrently for each subscriber to `filter` and collect results.
    pub async fn map<CallbackFuture, FutureOutput>(
        &self,
        filter: &Filter,
        callback: impl FnMut(Arc<Stub>) -> CallbackFuture,
    ) -> Vec<FutureOutput>
    where
        CallbackFuture: Future<Output = FutureOutput>,
    {
        let Some(topic) = self.topics.lock().await.get(filter).cloned() else {
            return Vec::new();
        };

        topic.map(callback).await
    }
}

impl<Stub> Topic<Stub>
where
    Stub: Send + Sync + SubscribableStub + 'static,
{
    /// Create an empty topic.
    pub async fn new() -> Self {
        Self::new_with_filtered_topic_info::<()>(None).await
    }

    async fn new_with_filtered_topic_info<Filter>(
        maybe_filtered_topic_info: Option<FilteredTopicInfo<Filter, Stub>>,
    ) -> Self
    where
        Filter: Eq + Hash + Send + Sync + Clone + 'static,
    {
        let (sender, subscribed_stubs) = Routine::spawn(maybe_filtered_topic_info).await;

        Self {
            subscribed_stubs,
            routine_command_sender: sender,
        }
    }

    /// Subscribe a client stub. Subscribing an already subscribed stub is harmless.
    pub async fn subscribe(&self, stub: Arc<Stub>) {
        let (sender, receiver) = oneshot::channel();

        let Ok(()) = self
            .routine_command_sender
            .send(RoutineCommand::Subscribe {
                stub,
                confirmation_sender: sender,
            })
            .await
        else {
            return;
        };

        let _ = receiver.await;
    }

    /// Remove a client stub from the topic. Unsubscribing an unsubscribed stub is harmless.
    pub async fn unsubscribe(&self, stub: &Arc<Stub>) {
        let Some(stream_id) = stub.stream_id() else {
            // stub is already dead so we don't subscribe
            return;
        };

        let (sender, receiver) = oneshot::channel();

        let Ok(()) = self
            .routine_command_sender
            .send(RoutineCommand::Unsubscribe {
                stream_id,
                confirmation_sender: sender,
            })
            .await
        else {
            return;
        };

        let _ = receiver.await;
    }
}

impl<Stub> Topic<Stub>
where
    Stub: SubscribableStub,
{
    async fn has_subscribers(&self) -> bool {
        self.subscribed_stubs.read().await.iter().next().is_some()
    }

    /// Invoke a callback concurrently for every subscribed stub and collect results.
    pub async fn map<CallbackFuture, FutureOutput>(
        &self,
        mut callback: impl FnMut(Arc<Stub>) -> CallbackFuture,
    ) -> Vec<FutureOutput>
    where
        CallbackFuture: Future<Output = FutureOutput>,
    {
        self.spawn_callback_for_each_stub(&mut callback)
            .await
            .collect()
            .await
    }

    /// Invoke a callback concurrently for every subscribed stub.
    pub async fn for_each<CallbackFuture>(
        &self,
        mut callback: impl FnMut(Arc<Stub>) -> CallbackFuture,
    ) where
        CallbackFuture: Future<Output = ()>,
    {
        let mut tasks = self.spawn_callback_for_each_stub(&mut callback).await;
        while let Some(()) = tasks.next().await {}
    }

    async fn spawn_callback_for_each_stub<CallbackFuture, FutureOutput>(
        &self,
        callback: &mut impl FnMut(Arc<Stub>) -> CallbackFuture,
    ) -> FuturesUnordered<CallbackFuture>
    where
        CallbackFuture: Future<Output = FutureOutput>,
    {
        self.subscribed_stubs
            .read()
            .await
            .iter()
            .cloned()
            .map(callback)
            .collect()
    }
}
