use async_trait::async_trait;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    pub content_type: Option<String>,
    pub total_length: Option<u64>,
}

/// Why a store refused a write: a class and a system number, never text that could hold a path or a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Refused,
    Purged,
    Budget,
    Io(Option<i32>),
}

#[async_trait]
pub trait ByteStore: Send + Sync {
    async fn open_reader(&self, key: &str) -> Option<Box<dyn StoreReader>>;
    async fn len(&self, key: &str) -> Option<u64>;
    async fn version(&self, key: &str) -> Option<(u64, u64)> {
        self.open_reader(key).await?.version()
    }
    async fn contains(&self, key: &str) -> bool;
    async fn get_range(&self, key: &str, start: u64, len: u64) -> Option<Vec<u8>>;
    async fn meta(&self, key: &str) -> Option<Meta>;
    async fn begin_write(&self, key: &str, meta: Meta) -> Option<Box<dyn StoreWriter>>;
    async fn try_begin_write(&self, key: &str, meta: Meta) -> Result<Box<dyn StoreWriter>, Refusal> {
        self.begin_write(key, meta).await.ok_or(Refusal::Refused)
    }
    async fn remove(&self, key: &str);
    async fn keep(&self, _key: &str) {}
}

#[async_trait]
pub trait StoreReader: Send {
    fn version(&self) -> Option<(u64, u64)>;
    async fn get_range(&mut self, start: u64, len: u64) -> Option<Vec<u8>>;
}

#[async_trait]
pub trait StoreWriter: Send {
    // Dropping a writer without commit discards the entry, like abort.
    async fn append(&mut self, bytes: &[u8]) -> bool;
    async fn commit(self: Box<Self>) -> bool;
    // Commits only when exactly `length` bytes were appended; a short or long body is discarded.
    async fn commit_exact(self: Box<Self>, length: u64) -> bool;
    async fn abort(self: Box<Self>);

    async fn try_append(&mut self, bytes: &[u8]) -> Result<(), Refusal> {
        self.append(bytes).await.then_some(()).ok_or(Refusal::Refused)
    }
    async fn try_commit(self: Box<Self>) -> Result<(), Refusal> {
        self.commit().await.then_some(()).ok_or(Refusal::Refused)
    }
    async fn try_commit_exact(self: Box<Self>, length: u64) -> Result<(), Refusal> {
        self.commit_exact(length).await.then_some(()).ok_or(Refusal::Refused)
    }
}
