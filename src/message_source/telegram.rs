//! Telegram bot via long polling.

use anyhow::{anyhow, Result};
use reqwest::Client;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex as TokioMutex;

use crate::store::Store;

/// Telegram bot using long polling (no webhook needed).
pub struct TelegramBot {
    /// Bot API token that identifies the bot.
    token: String,
    /// Shared HTTP client for the Telegram API.
    client: Client,
    /// Knowledge base written to on capture.
    store: Arc<Store>,
    /// Embedding model used when storing captures; None stores without embeddings.
    embedder: Option<Arc<crate::search::Embedder>>,
    /// Last processed update id; polling resumes after it so no update is handled twice.
    offset: TokioMutex<i64>,
}

/// Envelope of a `getUpdates` reply.
#[derive(Debug, Deserialize)]
struct TgResponse {
    /// Whether the API accepted the call.
    ok: bool,
    /// The batch of updates, absent when the call failed or nothing arrived.
    result: Option<Vec<TgUpdate>>,
}

/// One element of a `getUpdates` batch.
#[derive(Debug, Deserialize)]
struct TgUpdate {
    /// Telegram's monotonic update id; drives the polling offset.
    update_id: i64,
    /// A private or group message, when the update carries one.
    message: Option<TgMessage>,
    /// A channel post, when the update carries one instead of a message.
    channel_post: Option<TgMessage>,
}

/// A message from a chat, per the Telegram wire shape.
#[derive(Debug, Deserialize)]
struct TgMessage {
    /// Per-chat message id; used to build the entry id for saved notes.
    message_id: i64,
    /// The chat the message belongs to.
    chat: TgChat,
    /// Message text, present for text messages.
    text: Option<String>,
    /// Media caption, present when the message has one; used when `text` is absent.
    caption: Option<String>,
    /// Parsed link and formatting entities in the message; empty when absent.
    #[serde(default)]
    entities: Vec<TgEntity>,
}

/// The chat a message belongs to.
#[derive(Debug, Deserialize)]
struct TgChat {
    /// Chat id; the target for replies.
    id: i64,
}

/// One parsed entity (a link or mention) in a message.
#[derive(Debug, Deserialize)]
struct TgEntity {
    /// Entity type from the wire (`url`, `text_link`, ...).
    #[serde(rename = "type")]
    kind: String,
    /// Target URL, present only for `text_link` entities.
    url: Option<String>,
    /// Byte offset of the entity, per the Telegram wire shape. Deserialised but
    /// not read: Pliny needs only the kind and the URL.
    #[allow(dead_code, reason = "mirrors the Telegram wire shape; unread")]
    offset: i64,
    /// Length in bytes of the entity, per the Telegram wire shape. Deserialised
    /// but not read.
    #[allow(dead_code, reason = "mirrors the Telegram wire shape; unread")]
    length: i64,
}

/// Reply to a `sendMessage` call.
#[derive(Deserialize)]
struct TgSendResponse {
    /// Whether the message was sent.
    ok: bool,
}

impl TelegramBot {
    /// Build a bot writing to `store`, optionally embedding captures.
    pub fn new(
        token: String,
        store: Arc<Store>,
        embedder: Option<Arc<crate::search::Embedder>>,
    ) -> Self {
        Self {
            token,
            client: Client::new(),
            store,
            embedder,
            offset: TokioMutex::new(-1),
        }
    }

    /// Insert an entry through the shared write path, so a capture from chat is
    /// indexed exactly like one from the dashboard.
    fn insert(&self, entry: &crate::core::Entry) -> bool {
        crate::store::store_entry(&self.store, self.embedder.as_deref(), entry).unwrap_or(false)
    }

    /// Poll for updates and process them. Returns processed count.
    async fn poll_updates(&self) -> Result<usize> {
        let offset = *self.offset.lock().await + 1;
        let url = format!(
            "https://api.telegram.org/bot{}/getUpdates?timeout=10&offset={}",
            self.token, offset
        );
        let resp = self
            .client
            .get(&url)
            .send()
            .await?
            .json::<TgResponse>()
            .await?;
        if !resp.ok {
            return Err(anyhow!("Telegram API returned ok=false"));
        }

        let updates = resp.result.unwrap_or_default();
        let count = updates.len();

        for upd in &updates {
            if upd.update_id + 1 > *self.offset.lock().await {
                *self.offset.lock().await = upd.update_id;
            }
            let msg = upd.message.as_ref().or(upd.channel_post.as_ref());
            if let Some(msg) = msg {
                self.process_message(msg).await;
            }
        }
        Ok(count)
    }

    /// Store one message: each URL it carries via the extractor, otherwise its text as a note, replying with the outcome.
    async fn process_message(&self, msg: &TgMessage) {
        let text = msg.text.as_deref().or(msg.caption.as_deref()).unwrap_or("");
        let chat_id = msg.chat.id.to_string();

        // Extract URLs from text and entities
        let urls: Vec<&str> = {
            let entity_urls: Vec<&str> = msg
                .entities
                .iter()
                .filter(|e| e.kind == "url" || e.kind == "text_link")
                .filter_map(|e| e.url.as_deref())
                .collect();

            if entity_urls.is_empty() {
                // Fallback: extract URLs from text via simple regex
                text.split_whitespace()
                    .filter(|w| w.starts_with("http://") || w.starts_with("https://"))
                    .collect()
            } else {
                entity_urls
            }
        };

        if urls.is_empty() {
            // Plain text without URLs — save as a note
            if !text.is_empty() {
                let entry = crate::core::Entry {
                    id: crate::core::EntryId(format!("tg-{}", msg.message_id)),
                    source_url: String::new(),
                    title: text.chars().take(80).collect(),
                    content: text.to_string(),
                    source_type: crate::core::SourceType::Note,
                    tags: vec!["telegram".into()],
                    created_at: chrono::Utc::now(),
                    author: crate::core::Author::Human,
                    derived_from: Vec::new(),
                    confidence: 1.0,
                };
                let inserted = self.insert(&entry);
                if inserted {
                    let _ = self.reply(&chat_id, "Saved your note.").await;
                }
            }
            return;
        }

        let ingest_client = reqwest::Client::builder()
            .user_agent("Pliny/0.1")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        for url in urls {
            let result = crate::extractors::extract(&ingest_client, url).await;
            match result {
                Ok(Some(entry)) => {
                    let title = entry.title.clone();
                    let source = entry.source_type.as_str().to_string();
                    let inserted = self.insert(&entry);
                    if inserted {
                        let _ = self
                            .reply(&chat_id, &format!("Saved: {} [{}]", title, source))
                            .await;
                    } else {
                        let _ = self.reply(&chat_id, "Already saved.").await;
                    }
                }
                Ok(None) => {
                    let _ = self
                        .reply(&chat_id, &format!("Could not extract: {}", url))
                        .await;
                }
                Err(e) => {
                    let _ = self.reply(&chat_id, &format!("Error: {}", e)).await;
                }
            }
        }
    }

    /// Run the polling loop forever.
    pub async fn run_loop(&self) {
        loop {
            match self.poll_updates().await {
                Ok(_) => tokio::time::sleep(Duration::from_secs(2)).await,
                Err(e) => {
                    tracing::warn!("Telegram poll error: {e}, retrying in 5s");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    }

    /// Send a text reply.
    pub async fn reply(&self, chat_id: &str, text: &str) -> Result<()> {
        let url = format!("https://api.telegram.org/bot{}/sendMessage", self.token);
        let resp = self
            .client
            .post(&url)
            .json(&serde_json::json!({
                "chat_id": chat_id,
                "text": text,
                "disable_notification": true,
            }))
            .send()
            .await?;
        let body: TgSendResponse = resp.json().await?;
        if !body.ok {
            Err(anyhow!("sendMessage returned ok=false"))
        } else {
            Ok(())
        }
    }
}
