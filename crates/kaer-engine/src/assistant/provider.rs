//! The assistant's model provider, from `settings.assistant`
//! `{provider: anthropic|openai|mock, model, base_url, effort, fallbacks}` and
//! the secrets `anthropic_api_key` / `openai_api_key`. Keys stay in the engine.

use crate::engine::Engine;
use kaer_agent::{AnthropicConfig, AnthropicProvider, Effort, MockProvider, OpenAiConfig, OpenAiProvider, Provider, Secret};
use kaer_core::{KaerError, Result};
use kaer_store::config::Provider as ProviderKind;
use std::sync::Arc;

/// Where to set up the assistant.
const SETTINGS_HINT: &str = "add it in Settings > Assistant";

/// The provider and model a run uses.
pub(crate) struct Choice {
    pub provider: Arc<dyn Provider>,
    pub model: String,
    pub effort: Option<Effort>,
    /// `RunOptions::context_budget_tokens` for this model; `None` keeps the
    /// default (Anthropic: the loop also caps it by the model's known window).
    pub context_budget: Option<u64>,
}

/// Context window assumed for an OpenAI-compatible model whose window is not
/// known (local servers, new models): small enough for typical local setups.
pub(crate) const UNKNOWN_WINDOW: u64 = 32_768;

/// Context windows of well-known OpenAI models, by model-id prefix (more
/// specific first). An `org/` prefix (routers) is ignored. Older models whose
/// window cannot even hold the tool catalog (gpt-4 8k, gpt-3.5) are left to
/// [`UNKNOWN_WINDOW`]: a budget below the fixed system + tools size would
/// summarize on every turn without ever getting under it.
const OPENAI_WINDOWS: &[(&str, u64)] = &[
    ("gpt-4.1", 1_047_576),
    ("gpt-4.5", 128_000),
    ("gpt-5", 400_000),
    ("gpt-4o", 128_000),
    ("chatgpt-4o", 128_000),
    ("gpt-4-turbo", 128_000),
    ("gpt-4-1106", 128_000),
    ("gpt-4-0125", 128_000),
    ("gpt-oss", 131_072),
    ("o1-mini", 128_000),
    ("o1-preview", 128_000),
    ("o1", 200_000),
    ("o3", 200_000),
    ("o4-mini", 200_000),
];

/// The context window of an OpenAI-compatible `model`, when known.
pub(crate) fn openai_window(model: &str) -> Option<u64> {
    let m = model.trim().to_ascii_lowercase();
    let m = m.rsplit('/').next().unwrap_or("");
    OPENAI_WINDOWS.iter().find(|(prefix, _)| m.starts_with(prefix)).map(|(_, w)| *w)
}

/// Compaction budget for an OpenAI-compatible run: 60 % of the model's window
/// (as the loop does for windows it knows), from the provider, the table of
/// known models, else [`UNKNOWN_WINDOW`]. The 600k default suits only very
/// large windows, so without this local models would never compact.
pub(crate) fn openai_budget(model: &str, provider_window: Option<u64>) -> u64 {
    let window = provider_window.or_else(|| openai_window(model)).unwrap_or(UNKNOWN_WINDOW);
    window / 5 * 3
}

/// `low|medium|high|xhigh|max` (anything else: high).
pub(crate) fn effort(s: &str) -> Effort {
    match s.trim().to_ascii_lowercase().as_str() {
        "low" => Effort::Low,
        "medium" => Effort::Medium,
        "xhigh" | "x-high" => Effort::XHigh,
        "max" => Effort::Max,
        _ => Effort::High,
    }
}

/// The model the offline demo (mock) provider reports.
pub(crate) const MOCK_MODEL: &str = "mock";

/// The model label a run reports: always [`MOCK_MODEL`] for the mock
/// provider (a saved Claude model must not label the demo), else the saved
/// model or `fallback` when none is saved.
fn model_for(provider_id: &str, saved: &str, fallback: &str) -> String {
    let saved = saved.trim();
    if provider_id == kaer_agent::mock::PROVIDER_ID {
        MOCK_MODEL.to_string()
    } else if saved.is_empty() {
        fallback.to_string()
    } else {
        saved.to_string()
    }
}

/// Build the provider for the next run. A provider set with
/// `Engine::assistant_set_provider` (tests, demos) wins over settings.
pub(crate) fn choose(engine: &Engine) -> Result<Choice> {
    let s = engine.settings().assistant;
    let effort = Some(effort(&s.effort));
    if let Some(p) = engine.assistant.provider_override() {
        let model = model_for(p.id(), &s.model, MOCK_MODEL);
        return Ok(Choice { provider: p, model, effort, context_budget: None });
    }
    let model = s.model.trim().to_string();
    let provider: Arc<dyn Provider> = match s.provider {
        ProviderKind::Mock => {
            let provider: Arc<dyn Provider> = Arc::new(MockProvider::demo());
            let model = model_for(provider.id(), &model, MOCK_MODEL);
            return Ok(Choice { provider, model, effort, context_budget: None });
        }
        ProviderKind::Anthropic => {
            let key = key(engine, "anthropic_api_key")?
                .ok_or_else(|| KaerError::not_found("no Anthropic API key is set").at("anthropic_api_key").with_hint(SETTINGS_HINT))?;
            let mut cfg = AnthropicConfig::new(Secret::new(key));
            if let Some(url) = s.base_url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
                cfg.base_url = url.trim_end_matches('/').to_string();
            }
            cfg.refusal_fallback = s.fallbacks;
            Arc::new(AnthropicProvider::new(cfg).map_err(provider_error)?)
        }
        ProviderKind::Openai => {
            let base = s.base_url.as_deref().map(str::trim).filter(|u| !u.is_empty()).unwrap_or(kaer_agent::openai::DEFAULT_BASE_URL).to_string();
            let key = key(engine, "openai_api_key")?;
            if key.is_none() && base.contains("api.openai.com") {
                return Err(KaerError::not_found("no OpenAI API key is set").at("openai_api_key").with_hint(SETTINGS_HINT));
            }
            if model.is_empty() {
                return Err(KaerError::invalid("no model is set for the OpenAI-compatible provider").at("model").with_hint("set a model in Settings > Assistant"));
            }
            let mut cfg = OpenAiConfig::new(base);
            cfg.api_key = key.map(Secret::new);
            let provider: Arc<dyn Provider> = Arc::new(OpenAiProvider::new(cfg).map_err(provider_error)?);
            let context_budget = Some(openai_budget(&model, provider.context_window(&model)));
            return Ok(Choice { provider, model, effort, context_budget });
        }
    };
    let model = if model.is_empty() { kaer_agent::anthropic::DEFAULT_MODEL.to_string() } else { model };
    Ok(Choice { provider, model, effort, context_budget: None })
}

fn key(engine: &Engine, name: &str) -> Result<Option<String>> {
    Ok(engine.secret(name)?.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()))
}

fn provider_error(e: kaer_agent::AgentError) -> KaerError {
    KaerError::invalid(e.message().to_string()).with_hint("check the provider settings in Settings > Assistant")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mock_provider_always_reports_the_mock_model() {
        assert_eq!(model_for(kaer_agent::mock::PROVIDER_ID, "claude-opus-5-5", MOCK_MODEL), "mock");
        assert_eq!(model_for(MockProvider::demo().id(), "", MOCK_MODEL), "mock");
        assert_eq!(model_for("anthropic", " claude-x ", "d"), "claude-x");
        assert_eq!(model_for("anthropic", "  ", "d"), "d");
    }

    #[test]
    fn openai_compatible_runs_compact_within_the_model_window() {
        assert_eq!(openai_window("gpt-4o-mini"), Some(128_000));
        assert_eq!(openai_window("openai/GPT-4.1-mini"), Some(1_047_576));
        assert_eq!(openai_window("gpt-4.5-preview"), Some(128_000), "not the 8k gpt-4");
        assert_eq!(openai_window("gpt-4-0125-preview"), Some(128_000));
        assert_eq!(openai_window("gpt-4-0613"), None, "too small for the catalog: the default budget");
        assert_eq!(openai_window("o1-mini"), Some(128_000));
        assert_eq!(openai_window("o3"), Some(200_000));
        assert_eq!(openai_window("llama3.1:8b"), None);
        assert_eq!(openai_budget("llama3.1:8b", None), UNKNOWN_WINDOW / 5 * 3);
        assert_eq!(openai_budget("gpt-4o", None), 76_800);
        assert_eq!(openai_budget("llama3.1:8b", Some(8_192)), 4_914, "a window the provider reports wins");

        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(crate::engine::EngineOptions::isolated(dir.path())).unwrap();
        // A local server with an unknown model: a conservative budget, far below the 600k default.
        engine.patch_settings(&serde_json::json!({"assistant": {"provider": "openai", "base_url": "http://127.0.0.1:11434/v1", "model": "llama3.1:8b"}})).unwrap();
        let c = choose(&engine).unwrap();
        assert_eq!(c.context_budget, Some(UNKNOWN_WINDOW / 5 * 3));
        assert!(c.context_budget.unwrap() < kaer_agent::RunOptions::default().context_budget_tokens);
        engine.patch_settings(&serde_json::json!({"assistant": {"model": "openai/gpt-4o"}})).unwrap();
        assert_eq!(choose(&engine).unwrap().context_budget, Some(76_800));
        // Anthropic and the offline demo keep the default.
        engine.patch_settings(&serde_json::json!({"assistant": {"provider": "mock"}})).unwrap();
        assert_eq!(choose(&engine).unwrap().context_budget, None);
    }

    #[test]
    fn efforts() {
        assert_eq!(effort("LOW"), Effort::Low);
        assert_eq!(effort("xhigh"), Effort::XHigh);
        assert_eq!(effort("whatever"), Effort::High);
    }
}
