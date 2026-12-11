use serde_json::json;

use crate::prompt::locale_of;
use crate::provider::{Completion, MessagesRequest, MessagesResponse, Mode, Provider, Usage};

pub const DEMO_MODEL: &str = "demo";
pub const DEMO_TEXT_NL: &str =
    "De AI draait in demomodus: er is geen API-sleutel ingesteld. Er is niets gewijzigd.";
pub const DEMO_TEXT_EN: &str =
    "The AI is running in demo mode: no API key is configured. Nothing was changed.";

#[derive(Debug, Clone, Copy, Default)]
pub struct DemoProvider;

pub fn demo_text(system: &str) -> &'static str {
    match locale_of(system) {
        Some(kernel::Locale::Nl) => DEMO_TEXT_NL,
        _ => DEMO_TEXT_EN,
    }
}

impl Provider for DemoProvider {
    fn mode(&self) -> Mode {
        Mode::Demo
    }

    fn model(&self) -> &str {
        DEMO_MODEL
    }

    fn complete<'a>(&'a self, request: &'a MessagesRequest) -> Completion<'a> {
        let text = demo_text(&request.system);
        Box::pin(async move {
            Ok(MessagesResponse {
                content: vec![json!({ "type": "text", "text": text })],
                stop_reason: "end_turn".into(),
                usage: Usage::default(),
            })
        })
    }
}
