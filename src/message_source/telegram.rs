//! Telegram bot via long polling.

use anyhow::{Result, anyhow};
use reqwest::Client;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex as TokioMutex;

use crate::store::Store;

/// Telegram's Bot API origin.
///
/// A field on the bot rather than a literal in two format strings: the failure
/// path is the one that matters, and it cannot be exercised against the real API.
const API_BASE: &str = "https://api.telegram.org";

/// True when the message is a bot command: `/name` or `/name@Bot`, as the whole
/// first token.
///
/// Telegram's own syntax, so `/status` is a command and `/r/rust` is content.
/// A command is an instruction for the bot, never an entry: `/status` was stored
/// as a note once, which is exactly the confusion this predicate prevents.
fn is_bot_command(text: &str) -> bool {
    let Some(first) = text.split_whitespace().next() else {
        return false;
    };
    let Some(rest) = first.strip_prefix('/') else {
        return false;
    };
    let (name, bot) = match rest.split_once('@') {
        Some((name, bot)) => (name, Some(bot)),
        None => (rest, None),
    };
    if let Some(bot) = bot {
        let valid = !bot.is_empty() && bot.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid {
            return false;
        }
    }
    !name.is_empty()
        && name.len() <= 32
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// One line naming what the API refused and why.
///
/// `ok=false` alone is undiagnosable: a 409 (another poller) and a 401 (a bad
/// token) read the same in the log. The body carries the reason; keep it.
fn api_failure(what: &str, code: Option<i64>, description: Option<&str>) -> String {
    format!(
        "Telegram {what} failed: error_code {}, {}",
        code.map_or_else(|| "none".to_string(), |c| c.to_string()),
        description.unwrap_or("no description")
    )
}

/// Telegram bot using long polling (no webhook needed).
pub struct TelegramBot {
    /// Bot API token that identifies the bot.
    token: String,
    /// Bot API origin; tests point this at a local server.
    api_base: String,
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
    /// HTTP-like error code the API reports on failure (409, 401, ...).
    error_code: Option<i64>,
    /// Human-readable reason the API reports on failure.
    description: Option<String>,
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
    /// HTTP-like error code the API reports on failure.
    error_code: Option<i64>,
    /// Human-readable reason the API reports on failure.
    description: Option<String>,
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
            api_base: API_BASE.to_string(),
            client: Client::new(),
            store,
            embedder,
            offset: TokioMutex::new(-1),
        }
    }

    /// Absolute URL for one Bot API method.
    fn api_url(&self, method: &str) -> String {
        format!("{}/bot{}/{}", self.api_base, self.token, method)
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
            "{}?timeout=10&offset={}",
            self.api_url("getUpdates"),
            offset
        );
        let resp = self
            .client
            .get(&url)
            .send()
            .await?
            .json::<TgResponse>()
            .await?;
        if !resp.ok {
            return Err(anyhow!(api_failure(
                "getUpdates",
                resp.error_code,
                resp.description.as_deref()
            )));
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

        // A command is an instruction, not content. Storing `/status` as a note
        // is the failure this guard exists for; silence is right, because in a
        // group the command may be meant for another bot.
        if is_bot_command(text) {
            tracing::debug!("ignoring bot command: {text}");
            return;
        }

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
        let url = self.api_url("sendMessage");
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
            Err(anyhow!(api_failure(
                "sendMessage",
                body.error_code,
                body.description.as_deref()
            )))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::prelude::*;

    fn bot(api_base: &str, store: Arc<Store>) -> TelegramBot {
        TelegramBot {
            token: "tok".to_string(),
            api_base: api_base.to_string(),
            client: Client::new(),
            store,
            embedder: None,
            offset: TokioMutex::new(-1),
        }
    }

    #[test]
    fn only_telegrams_command_syntax_is_a_command() {
        for command in ["/status", "/status@PlinyIngestBot", "/start", "/a_b"] {
            assert!(is_bot_command(command), "{command} is a command");
        }
        for content in [
            "/r/rust is a subreddit",
            "/",
            "/a-b",
            "hello /status",
            "https://example.com/a",
            "",
        ] {
            assert!(!is_bot_command(content), "{content} is not a command");
        }
    }

    #[tokio::test]
    async fn a_failed_poll_names_the_api_reason() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/bottok/getUpdates");
            then.status(409)
                .header("content-type", "application/json")
                .body(
                    r#"{"ok":false,"error_code":409,
                        "description":"Conflict: terminated by other getUpdates request"}"#,
                );
        });

        let bot = bot(
            &server.base_url(),
            Arc::new(Store::open_in_memory().unwrap()),
        );
        let error = bot.poll_updates().await.unwrap_err().to_string();

        // `ok=false` alone cost two days of undiagnosable warnings: the code and
        // the reason are the whole point of this message.
        assert!(error.contains("409"), "the code must survive: {error}");
        assert!(
            error.contains("Conflict"),
            "the API's reason must survive: {error}"
        );
    }

    #[tokio::test]
    async fn a_bot_command_is_not_stored_as_a_note() {
        let server = MockServer::start();
        let updates = r#"{"ok":true,"result":[
            {"update_id":1,"message":{"message_id":1,"chat":{"id":7},"text":"/status"}},
            {"update_id":2,"message":{"message_id":2,"chat":{"id":7},"text":"a real note"}}
        ]}"#;
        server.mock(|when, then| {
            when.method(GET).path("/bottok/getUpdates");
            then.status(200)
                .header("content-type", "application/json")
                .body(updates);
        });
        server.mock(|when, then| {
            when.method(POST).path("/bottok/sendMessage");
            then.status(200)
                .header("content-type", "application/json")
                .body(r#"{"ok":true}"#);
        });

        let store = Arc::new(Store::open_in_memory().unwrap());
        let bot = bot(&server.base_url(), Arc::clone(&store));
        let processed = bot.poll_updates().await.unwrap();

        assert_eq!(processed, 2, "both updates were polled");
        assert_eq!(
            store.count().unwrap(),
            1,
            "only the note may become an entry"
        );
        assert!(
            store.search_fts("status", 10).unwrap().is_empty(),
            "the command must leave no entry behind"
        );
        assert_eq!(
            store.search_fts("real note", 10).unwrap().len(),
            1,
            "the note must still be stored"
        );
    }
}
