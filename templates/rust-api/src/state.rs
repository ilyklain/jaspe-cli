use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub name: String,
}

#[derive(Debug, Default)]
struct Store {
    next_id: u64,
    items: BTreeMap<u64, Item>,
}

#[derive(Debug, Clone, Default)]
pub struct AppState {
    store: Arc<RwLock<Store>>,
}

impl AppState {
    pub async fn list(&self) -> Vec<Item> {
        self.store.read().await.items.values().cloned().collect()
    }

    pub async fn get(&self, id: u64) -> Option<Item> {
        self.store.read().await.items.get(&id).cloned()
    }

    pub async fn create(&self, name: String) -> Item {
        let mut store = self.store.write().await;
        store.next_id += 1;
        let item = Item { id: store.next_id, name };
        store.items.insert(item.id, item.clone());
        item
    }

    pub async fn delete(&self, id: u64) -> bool {
        self.store.write().await.items.remove(&id).is_some()
    }
}
