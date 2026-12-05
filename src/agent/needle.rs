//! The Needle adapter: a loopback process behind the `ModelAdapter` seam.
//!
//! Needle has no Rust binding, so it is reached as a process. One request per turn,
//! carrying the intent and the capabilities this scope may reach; the answer is a
//! list of calls. Nothing here interprets the model's words: the harness does that.
//!
//! Confidence is carried and NOT acted on. After a LoRA merge the head reports
//! 0.97 on correct calls and 0.96 on wrong ones, so routing on it would manufacture
//! false assurance; approval of a `Plan` is what actually protects the store.

use avlu::{Call, ModelAdapter, ModelError, Request, Turn};
use serde_json::{Value, json};

/// A model behind an HTTP loopback bridge.
pub struct NeedleAdapter {
    /// Where the bridge listens, without a trailing slash.
    pub endpoint: String,
    /// How long to wait, in seconds.
    pub timeout_secs: u64,
}

impl NeedleAdapter {
    /// An adapter aimed at a bridge on `endpoint`.
    #[must_use]
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            timeout_secs: 120,
        }
    }
}

/// The capability specs as the JSON tool list the model is shown: name,
/// description and parameter schema, in the order the surface declared them.
fn tools_of(request: &Request) -> Vec<Value> {
    request
        .capabilities
        .iter()
        .map(|spec| {
            json!({
                "name": spec.name,
                "description": spec.description,
                "parameters": spec.schema,
            })
        })
        .collect()
}

impl ModelAdapter for NeedleAdapter {
    fn choose(&self, request: &Request) -> Result<Turn, ModelError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(self.timeout_secs))
            .build()
            .map_err(|e| ModelError::new(format!("client: {e}")))?;

        let body = json!({
            "intent": request.intent,
            "tools": tools_of(request),
        });

        let response = client
            .post(format!("{}/turn", self.endpoint))
            .json(&body)
            .send()
            .map_err(|e| ModelError::new(format!("bridge unreachable: {e}")))?;

        let status = response.status();
        let text = response
            .text()
            .map_err(|e| ModelError::new(format!("bridge read: {e}")))?;
        if !status.is_success() {
            return Err(ModelError::new(format!("bridge answered {status}: {text}")));
        }

        let parsed: Value = serde_json::from_str(&text)
            .map_err(|e| ModelError::new(format!("bridge sent unparseable json: {e}")))?;

        let calls = parsed
            .get("calls")
            .and_then(|c| c.as_array())
            .ok_or_else(|| ModelError::new("bridge reply has no calls array"))?
            .iter()
            .filter_map(|item| {
                let name = item.get("name")?.as_str()?.to_owned();
                let arguments = item.get("arguments").cloned().unwrap_or_else(|| json!({}));
                Some(Call::new(name, arguments))
            })
            .collect();

        Ok(Turn {
            calls,
            message: None,
            confidence: parsed
                .get("confidence")
                .and_then(serde_json::Value::as_f64)
                .map(|c| c as f32),
        })
    }
}
