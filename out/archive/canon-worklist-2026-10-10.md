# Canon documentation worklist

Generated from `cargo clippy --all-targets` with the canon lint set enabled.
Total error sites: **230**

## src/backup/mod.rs  (2)

- L17  `pub server_url: String,`  — docs: a struct field
- L18  `pub email: String,`  — docs: a struct field

## src/config.rs  (9)

- L15  `pub data_dir: PathBuf,`  — docs: a struct field
- L16  `pub port: u16,`  — docs: a struct field
- L17  `pub bind_host: String,`  — docs: a struct field
- L18  `pub deepseek_api_key: Option<String>,`  — docs: a struct field
- L19  `pub model_dir: PathBuf,`  — docs: a struct field
- L23  `pub fn from_env() -> Self {`  — docs: an associated function
- L53  `fn env_str(key: &str, default: &str) -> String {`  — docs: a function
- L57  `fn env_u16(key: &str, default: u16) -> u16 {`  — docs: a function
- L64  `fn env_path(key: &str, default: PathBuf) -> PathBuf {`  — docs: a function

## src/core/types.rs  (18)

- L183  `pub fn as_str(&self) -> String {`  — docs: a method
- L190  `pub fn from_wire(s: &str) -> Self {`  — docs: an associated function
- L213  `pub fn as_str(&self) -> &'static str {`  — docs: a method
- L222  `pub fn from_wire(s: &str) -> Option<Self> {`  — docs: an associated function
- L236  `pub from: EntryId,`  — docs: a struct field
- L237  `pub to: EntryId,`  — docs: a struct field
- L238  `pub kind: ConnectionKind,`  — docs: a struct field
- L239  `pub author: Author,`  — docs: a struct field
- L240  `pub note: String,`  — docs: a struct field
- L241  `pub confidence: f32,`  — docs: a struct field
- L242  `pub created_at: chrono::DateTime<chrono::Utc>,`  — docs: a struct field
- L248  `pub id: EntryId,`  — docs: a struct field
- L249  `pub source_url: String,`  — docs: a struct field
- L250  `pub title: String,`  — docs: a struct field
- L251  `pub content: String,`  — docs: a struct field
- L252  `pub source_type: SourceType,`  — docs: a struct field
- L253  `pub tags: Vec<String>,`  — docs: a struct field
- L254  `pub created_at: chrono::DateTime<chrono::Utc>,`  — docs: a struct field

## src/extractors/github.rs  (9)

- L17  `pub struct GitHubExtractor;`  — docs: a struct
- L99  `const USER_AGENT: &str = "Mozilla/5.0 (compatible; Pliny/0.1; +https://github.com/brsbyrk/`  — docs: a constant
- L135  `fn parse_owner_repo_str(url_str: &str) -> Option<(String, String)> {`  — docs: a function
- L172  `fn build_entry(title: &str, content: &str, url: &Url) -> Option<Entry> {`  — docs: a function
- L191  `struct GitHubRepo {`  — docs: a struct
- L192  `description: Option<String>,`  — docs: a field
- L193  `language: Option<String>,`  — docs: a field
- L195  `stargazers_count: u64,`  — docs: a field
- L197  `forks_count: u64,`  — docs: a field

## src/extractors/reddit.rs  (3)

- L39  `pub struct RedditExtractor;`  — docs: a struct
- L270  `fn unescape(s: &str) -> String {`  — docs: a function
- L280  `fn collapse(s: &str) -> String {`  — docs: a function

## src/extractors/twitter.rs  (24)

- L18  `pub struct XExtractor;`  — docs: a struct
- L193  `const USER_AGENT: &str = "Mozilla/5.0 (compatible; Pliny/0.1; +https://github.com/brsbyrk/`  — docs: a constant
- L235  `struct FxTwitterResponse {`  — docs: a struct
- L236  `tweet: FxTweet,`  — docs: a field
- L238  `thread: Vec<FxThreadTweet>,`  — docs: a field
- L242  `struct FxThreadTweet {`  — docs: a struct
- L243  `id: String,`  — docs: a field
- L244  `text: String,`  — docs: a field
- L245  `author: FxAuthor,`  — docs: a field
- L249  `struct FxTweet {`  — docs: a struct
- L250  `text: String,`  — docs: a field
- L251  `author: FxAuthor,`  — docs: a field
- L253  `media: FxMedia,`  — docs: a field
- L255  `public_metrics: FxMetrics,`  — docs: a field
- L259  `struct FxAuthor {`  — docs: a struct
- L260  `name: String,`  — docs: a field
- L261  `screen_name: String,`  — docs: a field
- L265  `struct FxMedia {`  — docs: a struct
- L267  `photos: Vec<FxPhoto>,`  — docs: a field
- L271  `struct FxPhoto {`  — docs: a struct
- L272  `url: Option<String>,`  — docs: a field
- L276  `struct FxMetrics {`  — docs: a struct
- L278  `like_count: u64,`  — docs: a field
- L280  `retweet_count: u64,`  — docs: a field

## src/extractors/web.rs  (1)

- L10  `pub struct WebExtractor;`  — docs: a struct

## src/extractors/youtube.rs  (9)

- L16  `pub struct YouTubeExtractor;`  — docs: a struct
- L87  `const USER_AGENT: &str = "Mozilla/5.0 (compatible; Pliny/0.1; +https://github.com/brsbyrk/`  — docs: a constant
- L91  `fn extract_video_id(url: &Url) -> Option<String> {`  — docs: a function
- L133  `async fn fetch_transcript(client: &reqwest::Client, video_id: &str) -> Option<String> {`  — docs: a function
- L225  `fn decode_xml_entities(s: &str) -> String {`  — docs: a function
- L239  `struct OEmbed {`  — docs: a struct
- L240  `title: String,`  — docs: a field
- L242  `author_name: String,`  — docs: a field
- L244  `description: Option<String>,`  — docs: a field

## src/feed/mod.rs  (9)

- L11  `feeds: Vec<String>,`  — docs: a field
- L12  `poll_interval: Duration,`  — docs: a field
- L13  `embedder: Option<std::sync::Arc<crate::search::Embedder>>,`  — docs: a field
- L71  `async fn poll_feed(`  — docs: a method
- L167  `pub struct FeedStats {`  — docs: a struct
- L168  `pub feeds_polled: usize,`  — docs: a struct field
- L169  `pub entries_found: usize,`  — docs: a struct field
- L170  `pub entries_new: usize,`  — docs: a struct field
- L171  `pub errors: usize,`  — docs: a struct field

## src/import/mod.rs  (14)

- L13  `Bookmarks, // Netscape HTML bookmarks`  — docs: a variant
- L14  `Pocket,    // Pocket HTML export`  — docs: a variant
- L15  `Raindrop,  // Raindrop CSV export`  — docs: a variant
- L16  `WhatsApp,  // WhatsApp chat export (.txt)`  — docs: a variant
- L17  `UrlList,   // One bare URL per line`  — docs: a variant
- L23  `pub url: String,`  — docs: a struct field
- L24  `pub title: String,`  — docs: a struct field
- L25  `pub tags: Vec<String>,`  — docs: a struct field
- L441  `fn host_of(url: &str) -> String {`  — docs: a function
- L586  `pub struct ImportStats {`  — docs: a struct
- L587  `pub total: usize,`  — docs: a struct field
- L588  `pub imported: usize,`  — docs: a struct field
- L589  `pub duplicates: usize,`  — docs: a struct field
- L590  `pub errors: usize,`  — docs: a struct field

## src/mcp/mod.rs  (15)

- L15  `const PROTOCOL_VERSION: &str = "2024-11-05";`  — docs: a constant
- L36  `store: Arc<Store>,`  — docs: a field
- L37  `embedder: Option<Embedder>,`  — docs: a field
- L41  `pub fn new(store: Arc<Store>, embedder: Option<Embedder>) -> Self {`  — docs: an associated function
- L92  `fn handle(&self, method: &str, params: Value) -> Result<Value, String> {`  — docs: a method
- L102  `fn initialize(&self) -> Value {`  — docs: a method
- L115  `fn tools_list(&self) -> Value {`  — docs: a method
- L208  `fn tools_call(&self, params: Value) -> Result<Value, String> {`  — docs: a method
- L235  `fn tool_search(&self, args: &Value) -> Result<String, String> {`  — docs: a method
- L271  `fn tool_ingest(&self, args: &Value) -> Result<String, String> {`  — docs: a method
- L302  `fn tool_note(&self, args: &Value) -> Result<String, String> {`  — docs: a method
- L328  `fn tool_get_entry(&self, args: &Value) -> Result<String, String> {`  — docs: a method
- L354  `fn tool_connect(&self, args: &Value) -> Result<String, String> {`  — docs: a method
- L391  `fn tool_list_connections(&self, args: &Value) -> Result<String, String> {`  — docs: a method
- L431  `fn tool_synthesize(&self, args: &Value) -> Result<String, String> {`  — docs: a method

## src/message_source/mod.rs  (6)

- L6  `pub chat_id: String,`  — docs: a struct field
- L7  `pub text: String,`  — docs: a struct field
- L8  `pub sender: Option<String>,`  — docs: a struct field
- L14  `fn name(&self) -> &str;`  — docs: a method
- L15  `async fn start(&self) -> anyhow::Result<()>;`  — docs: a method
- L16  `async fn reply(&self, chat_id: &str, text: &str) -> anyhow::Result<()>;`  — docs: a method

## src/message_source/telegram.rs  (27)

- L14  `token: String,`  — docs: a field
- L15  `client: Client,`  — docs: a field
- L16  `store: Arc<Store>,`  — docs: a field
- L17  `embedder: Option<Arc<crate::search::Embedder>>,`  — docs: a field
- L18  `offset: TokioMutex<i64>,`  — docs: a field
- L22  `struct TgResponse {`  — docs: a struct
- L23  `ok: bool,`  — docs: a field
- L24  `result: Option<Vec<TgUpdate>>,`  — docs: a field
- L28  `struct TgUpdate {`  — docs: a struct
- L29  `update_id: i64,`  — docs: a field
- L30  `message: Option<TgMessage>,`  — docs: a field
- L31  `channel_post: Option<TgMessage>,`  — docs: a field
- L35  `struct TgMessage {`  — docs: a struct
- L36  `message_id: i64,`  — docs: a field
- L37  `chat: TgChat,`  — docs: a field
- L38  `text: Option<String>,`  — docs: a field
- L39  `caption: Option<String>,`  — docs: a field
- L41  `entities: Vec<TgEntity>,`  — docs: a field
- L45  `struct TgChat {`  — docs: a struct
- L46  `id: i64,`  — docs: a field
- L50  `struct TgEntity {`  — docs: a struct
- L52  `kind: String,`  — docs: a field
- L53  `url: Option<String>,`  — docs: a field
- L65  `struct TgSendResponse {`  — docs: a struct
- L66  `ok: bool,`  — docs: a field
- L70  `pub fn new(`  — docs: an associated function
- L123  `async fn process_message(&self, msg: &TgMessage) {`  — docs: a method

## src/search/embed.rs  (4)

- L12  `const MAX_LENGTH: usize = 256;`  — docs: a constant
- L14  `pub struct Embedder {`  — docs: a struct
- L15  `session: Mutex<ort::session::Session>,`  — docs: a field
- L16  `tokenizer: tokenizers::Tokenizer,`  — docs: a field

## src/search/mod.rs  (8)

- L15  `pub id: String,`  — docs: a struct field
- L16  `pub title: String,`  — docs: a struct field
- L17  `pub source_url: String,`  — docs: a struct field
- L18  `pub source_type: String,`  — docs: a struct field
- L19  `pub created_at: String,`  — docs: a struct field
- L20  `pub snippet: String,`  — docs: a struct field
- L21  `pub tags: Vec<String>,`  — docs: a struct field
- L22  `pub starred: bool,`  — docs: a struct field

## src/server/mod.rs  (53)

- L26  `pub store: Arc<Store>,`  — docs: a struct field
- L27  `pub embedder: Option<Arc<crate::search::Embedder>>,`  — docs: a struct field
- L28  `pub data_dir: std::path::PathBuf,`  — docs: a struct field
- L112  `async fn health() -> Json<serde_json::Value> {`  — docs: a function
- L117  `struct SearchQuery {`  — docs: a struct
- L118  `q: Option<String>,`  — docs: a field
- L120  `limit: usize,`  — docs: a field
- L122  `page: usize,`  — docs: a field
- L124  `from: Option<String>,`  — docs: a field
- L126  `to: Option<String>,`  — docs: a field
- L128  `starred: Option<bool>,`  — docs: a field
- L131  `fn default_limit() -> usize {`  — docs: a function
- L135  `async fn search(`  — docs: a function
- L186  `struct IngestRequest {`  — docs: a struct
- L187  `url: String,`  — docs: a field
- L198  `async fn ingest(`  — docs: a function
- L235  `async fn stats(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, Stat`  — docs: a function
- L244  `struct NoteRequest {`  — docs: a struct
- L245  `content: String,`  — docs: a field
- L247  `title: Option<String>,`  — docs: a field
- L250  `async fn create_note(`  — docs: a function
- L296  `async fn get_entry(`  — docs: a function
- L323  `struct UpdateBody {`  — docs: a struct
- L325  `title: Option<String>,`  — docs: a field
- L327  `content: Option<String>,`  — docs: a field
- L330  `async fn delete_entry(`  — docs: a function
- L341  `async fn update_entry(`  — docs: a function
- L363  `async fn toggle_star(`  — docs: a function
- L374  `async fn list_connections(`  — docs: a function
- L399  `struct ConnectionBody {`  — docs: a struct
- L400  `from: String,`  — docs: a field
- L401  `to: String,`  — docs: a field
- L402  `kind: String,`  — docs: a field
- L404  `note: String,`  — docs: a field
- L407  `async fn create_connection(`  — docs: a function
- L428  `async fn random(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, Sta`  — docs: a function
- L442  `async fn on_this_day(`  — docs: a function
- L461  `async fn related_entries(`  — docs: a function
- L520  `struct CollectionBody {`  — docs: a struct
- L521  `name: Option<String>,`  — docs: a field
- L522  `entry_id: Option<String>,`  — docs: a field
- L525  `async fn list_collections(`  — docs: a function
- L539  `async fn create_collection(`  — docs: a function
- L551  `async fn add_to_collection(`  — docs: a function
- L564  `async fn serve_index() -> impl IntoResponse {`  — docs: a function
- L568  `async fn serve_frontend(req: axum::http::Request<axum::body::Body>) -> impl IntoResponse {`  — docs: a function
- L572  `fn serve_asset(path: &str) -> Response {`  — docs: a function
- L615  `struct SyncAccountBody {`  — docs: a struct
- L616  `email: String,`  — docs: a field
- L617  `server_url: String,`  — docs: a field
- L618  `password: String,`  — docs: a field
- L622  `struct SyncPasswordBody {`  — docs: a struct
- L623  `password: String,`  — docs: a field

## src/store/mod.rs  (17)

- L12  `conn: Mutex<Connection>,`  — docs: a field
- L16  `pub fn open(path: &Path) -> Result<Self> {`  — docs: an associated function
- L28  `pub fn open_in_memory() -> Result<Self> {`  — docs: an associated function
- L37  `pub fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {`  — docs: a method
- L41  `pub fn insert(&self, entry: &crate::core::Entry) -> Result<bool> {`  — docs: a method
- L74  `pub fn count(&self) -> Result<usize> {`  — docs: a method
- L537  `pub total: usize,`  — docs: a struct field
- L538  `pub db_size_mb: f64,`  — docs: a struct field
- L539  `pub by_source: std::collections::BTreeMap<String, usize>,`  — docs: a struct field
- L540  `pub top_tags: Vec<(String, usize)>,`  — docs: a struct field
- L541  `pub last_ingested: Option<LastEntry>,`  — docs: a struct field
- L545  `pub struct LastEntry {`  — docs: a struct
- L546  `pub title: String,`  — docs: a struct field
- L547  `pub source_type: String,`  — docs: a struct field
- L548  `pub created_at: String,`  — docs: a struct field
- L551  `fn f32_to_blob(data: &[f32]) -> Vec<u8> {`  — docs: a function
- L555  `fn blob_to_f32(blob: &[u8]) -> Vec<f32> {`  — docs: a function

## src/store/schema.rs  (2)

- L13  `const SCHEMA_SQL: &str = r#"`  — docs: a constant
- L97  `fn run_migrations(conn: &Connection) -> Result<()> {`  — docs: a function
