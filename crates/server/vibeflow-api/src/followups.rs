//! Follow-up prompts: after an answer, a model chosen in the configuration of the flow suggests
//! the next questions (`chat_flow.followUpPrompts`, stored in `chat_message.followUpPrompts`).

use crate::state::AppState;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use vibeflow_llm::ChatMessage;

/// Prompt used when the configuration gives none; `{history}` is the answer.
pub const DEFAULT_PROMPT: &str = "Here is a conversation: {history}. Suggest the three questions the user is most likely to ask next. Keep each question short.";

/// Provider key of the settings → chat model node.
fn node_of(provider: &str) -> &str {
    match provider {
        "ollama" => "chatOllama",
        p => p,
    }
}

/// The chosen model as `{name, config}`, or why it cannot be used.
pub fn chosen_model(settings: &Value) -> Result<Option<(Value, String)>, String> {
    if settings["status"] != true {
        return Ok(None);
    }
    let provider = settings["selectedProvider"].as_str().unwrap_or("");
    if provider.is_empty() || provider == "none" {
        return Err("no provider chosen".into());
    }
    let c = &settings[provider];
    let text = |k: &str| match &c[k] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let mut config = serde_json::Map::new();
    config.insert("modelName".into(), json!(text("modelName")));
    if let Ok(t) = text("temperature").parse::<f64>() {
        config.insert("temperature".into(), json!(t));
    }
    if !text("baseUrl").is_empty() {
        config.insert("baseUrl".into(), json!(text("baseUrl")));
    }
    if !text("credentialId").is_empty() {
        config.insert("credential".into(), json!(text("credentialId")));
    }
    let prompt = match text("prompt") {
        p if p.is_empty() => DEFAULT_PROMPT.to_string(),
        p => p,
    };
    Ok(Some((
        json!({"name": node_of(provider), "config": config}),
        prompt,
    )))
}

/// Schema of the answer: `{"questions": [..]}`.
fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {"questions": {"type": "array", "items": {"type": "string"}}},
        "required": ["questions"],
    })
}

/// Questions read in the answer of the model.
pub fn questions(answer: &str) -> Option<Vec<String>> {
    let v = vibeflow_llm::extract_json(answer)?;
    let list: Vec<String> = v["questions"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_string)
        .collect();
    (!list.is_empty()).then_some(list)
}

/// Follow-up questions for an answer, or `None` when they are off or could not be made.
/// A failure is written to the log: the answer is given without suggestions.
pub async fn generate(
    s: &AppState,
    workspace_id: &str,
    settings: &Value,
    answer: &str,
) -> Option<Vec<String>> {
    let (model, prompt) = match chosen_model(settings) {
        Ok(Some(m)) => m,
        Ok(None) => return None,
        Err(e) => {
            tracing::warn!("follow-up prompts: {e}");
            return None;
        }
    };
    let made = async {
        let m = crate::services::chat_model(s, workspace_id, &model).await?;
        let messages = vec![ChatMessage::user(prompt.replace("{history}", answer))];
        let cancel = CancellationToken::new();
        crate::docstore::pipeline::ask(m.as_ref(), messages, Some(schema()), &cancel)
            .await
            .map_err(|e| e.message)
    };
    match made.await {
        Ok(a) => {
            let q = questions(&a);
            if q.is_none() {
                tracing::warn!("follow-up prompts: the model gave no questions");
            }
            q
        }
        Err(e) => {
            tracing::warn!("follow-up prompts: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_choose_the_model() {
        let off = json!({"status": false, "selectedProvider": "chatOpenAI"});
        assert_eq!(chosen_model(&off), Ok(None));
        let none = json!({"status": true, "selectedProvider": "none"});
        assert!(chosen_model(&none).is_err());
        let ollama = json!({"status": true, "selectedProvider": "ollama", "ollama": {
            "baseUrl": "http://127.0.0.1:11434", "modelName": "qwen", "temperature": "0.7", "prompt": ""}});
        let (m, prompt) = chosen_model(&ollama).unwrap().unwrap();
        assert_eq!(
            m,
            json!({"name": "chatOllama", "config": {"modelName": "qwen", "temperature": 0.7, "baseUrl": "http://127.0.0.1:11434"}})
        );
        assert_eq!(prompt, DEFAULT_PROMPT);
        let openai = json!({"status": true, "selectedProvider": "chatOpenAI", "chatOpenAI": {
            "credentialId": "c1", "modelName": "gpt-4o-mini", "temperature": 0.9, "prompt": "Next? {history}"}});
        let (m, prompt) = chosen_model(&openai).unwrap().unwrap();
        assert_eq!(m["name"], "chatOpenAI");
        assert_eq!(m["config"]["credential"], "c1");
        assert_eq!(m["config"]["temperature"], 0.9);
        assert_eq!(prompt, "Next? {history}");
    }

    #[test]
    fn questions_are_read_in_the_answer() {
        assert_eq!(
            questions("```json\n{\"questions\": [\"How?\", \" \", \"Why?\"]}\n```"),
            Some(vec!["How?".to_string(), "Why?".to_string()])
        );
        assert_eq!(questions("{\"questions\": []}"), None);
        assert_eq!(questions("no json"), None);
    }
}
