//! Message source trait + dispatcher — pluggable chat platforms.

/// A parsed incoming message from any platform.
#[derive(Debug, Clone)]
pub struct IncomingMessage {
    /// Platform-specific conversation id the message came from, and the one a reply goes back to.
    pub chat_id: String,
    /// Message body exactly as sent, before any parsing.
    pub text: String,
    /// Display name or handle of the sender; `None` when the platform omits it.
    pub sender: Option<String>,
}

/// All chat platforms implement this trait.
#[async_trait::async_trait]
pub trait MessageSource: Send + Sync {
    /// Stable identifier for the platform, e.g. `telegram`.
    fn name(&self) -> &str;
    /// Run the platform's receive loop. Resolves only when the source stops; `Err` when it cannot come up.
    async fn start(&self) -> anyhow::Result<()>;
    /// Send `text` to the conversation `chat_id`; `Err` when the send fails.
    async fn reply(&self, chat_id: &str, text: &str) -> anyhow::Result<()>;
}

mod telegram;

use crate::store::Store;
use std::sync::Arc;

/// Start all configured message sources as background tasks.
///
/// `embedder` is shared with the HTTP API so a capture from chat is indexed
/// exactly like one from the dashboard.
pub fn start_bots(store: Arc<Store>, embedder: Option<Arc<crate::search::Embedder>>) {
    if let Ok(token) = std::env::var("PLINY_TELEGRAM_TOKEN") {
        if !token.is_empty() {
            let bot = telegram::TelegramBot::new(token, Arc::clone(&store), embedder);
            tokio::spawn(async move {
                tracing::info!("Telegram bot started");
                bot.run_loop().await;
            });
        }
    }
}
