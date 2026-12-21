use std::collections::HashSet;

use once_cell::sync::Lazy;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::config::AiGatewayConfig;

static BASE_MODEL_CATALOG: Lazy<Value> = Lazy::new(|| {
    serde_json::from_str(include_str!("models.json")).expect("embedded AI Gateway model catalog")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogModelOption {
    pub slug: String,
    pub display_name: String,
    pub description: String,
}

pub fn visible_catalog_model_options() -> Vec<CatalogModelOption> {
    catalog_models()
        .iter()
        .filter(|model| is_catalog_model_visible(model))
        .filter_map(|model| {
            let slug = model_slug(model)?.to_string();
            let display_name = model
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or(&slug)
                .to_string();
            let description = model
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Some(CatalogModelOption {
                slug,
                display_name,
                description,
            })
        })
        .collect()
}

/// The model-list protocol version follows the embedded official GPT catalog,
/// independently of CodexHub's application version.
pub(crate) fn codex_compatibility_version() -> String {
    catalog_models()
        .iter()
        .filter(|model| model_slug(model).is_some_and(|slug| slug.starts_with("gpt-")))
        .filter_map(|model| model.get("minimal_client_version").and_then(Value::as_str))
        .filter_map(|value| {
            let segments = value
                .split('.')
                .map(str::parse::<u64>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            let [major, minor, patch] = segments.as_slice() else {
                return None;
            };
            Some((*major, *minor, *patch))
        })
        .max()
        .map(|(major, minor, patch)| format!("{major}.{minor}.{patch}"))
        .expect("official GPT catalog must include a minimum Codex version")
}

#[cfg(test)]
pub fn configured_models_response(config: &AiGatewayConfig) -> Value {
    build_configured_models_response(config)
}

pub fn configured_models_etag(config: &AiGatewayConfig) -> String {
    let response = build_configured_models_response(config);
    configured_models_etag_from_response(&response)
}

pub fn configured_models_response_with_etag(config: &AiGatewayConfig) -> (Value, String) {
    let response = build_configured_models_response(config);
    let etag = configured_models_etag_from_response(&response);
    (response, etag)
}

fn build_configured_models_response(config: &AiGatewayConfig) -> Value {
    let catalog_models = catalog_models();

    let mut emitted = HashSet::new();
    let mut models = Vec::new();
    let mut priority = 0;

    for model_id in selected_codex_model_ids(config) {
        if !emitted.insert(model_id.clone()) {
            continue;
        }

        let model = catalog_models
            .iter()
            .find(|model| {
                model_slug(model) == Some(model_id.as_str()) && is_catalog_model_visible(model)
            })
            .cloned();
        let Some(mut model) = model else {
            continue;
        };
        normalize_deepseek_model(&mut model);
        if let Some(object) = model.as_object_mut() {
            object.insert("priority".to_string(), json!(priority));
        }
        priority += 1;
        models.push(model);
    }

    json!({ "models": models })
}

fn catalog_models() -> &'static Vec<Value> {
    BASE_MODEL_CATALOG
        .get("models")
        .and_then(Value::as_array)
        .expect("embedded AI Gateway model catalog must contain models array")
}

fn configured_models_etag_from_response(response: &Value) -> String {
    let serialized = serde_json::to_vec(response)
        .expect("configured models response should always serialize for etag");
    let digest = Sha256::digest(serialized);
    format!("\"sha256:{}\"", hex::encode(digest))
}

fn selected_codex_model_ids(config: &AiGatewayConfig) -> Vec<String> {
    config
        .codex_visible_models
        .iter()
        .map(|model| model.trim())
        .filter(|model| !model.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn model_slug(model: &Value) -> Option<&str> {
    model.get("slug").and_then(Value::as_str)
}

fn is_catalog_model_visible(model: &Value) -> bool {
    model
        .get("supported_in_api")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && model.get("visibility").and_then(Value::as_str) == Some("list")
}

fn normalize_deepseek_model(model: &mut Value) {
    let Some(slug) = model_slug(model) else {
        return;
    };
    if !slug.starts_with("deepseek-") {
        return;
    }

    let is_vision_flash = slug == "deepseek-v4-flash";
    if let Some(object) = model.as_object_mut() {
        object.insert("web_search_tool_type".to_string(), json!("text"));
        object.insert(
            "supports_image_detail_original".to_string(),
            Value::Bool(is_vision_flash),
        );
        object.insert(
            "input_modalities".to_string(),
            if is_vision_flash {
                json!(["text", "image"])
            } else {
                json!(["text"])
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config(models: &[&str]) -> AiGatewayConfig {
        AiGatewayConfig {
            codex_visible_models: models.iter().map(|model| model.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn configured_models_response_uses_codex_visible_models() {
        let config = config(&[
            "gpt-5.6-sol",
            "gpt-5.6-terra",
            "gpt-5.6-luna",
            "grok-4.6",
            "gpt-5.5",
            "deepseek-v4-pro",
            "deepseek-v4-flash",
            "GLM-5.3",
            "GLM-5.3-Flash",
            "gpt-6-sol",
            "gpt-6-luna",
            "gpt-6.1-sol",
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gpt-6.3-astra",
            "Opus-5.5",
            "custom-model",
            "codex-auto-review",
        ]);

        let response = configured_models_response(&config);
        let slugs: Vec<&str> = response["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| model["slug"].as_str().unwrap())
            .collect();

        assert_eq!(
            slugs,
            vec![
                "gpt-5.6-sol",
                "gpt-5.6-terra",
                "gpt-5.6-luna",
                "grok-4.6",
                "gpt-5.5",
                "deepseek-v4-pro",
                "deepseek-v4-flash",
                "GLM-5.3",
                "GLM-5.3-Flash",
                "gpt-6-sol",
                "gpt-6-luna",
                "gpt-6.1-sol",
                "gpt-6.2-sol",
                "gpt-6.2-astra",
                "gpt-6.3-astra",
                "Opus-5.5"
            ]
        );
        assert_eq!(response["models"][3]["display_name"], "Grok-4.6");
        assert_eq!(
            response["models"][3]["comp_hash"],
            "codexhub-grok-summary-v1"
        );
        assert_eq!(response["models"][5]["display_name"], "DeepSeek-V4-Pro");
        assert_eq!(response["models"][5]["comp_hash"], "3000");
        assert_eq!(response["models"][5]["apply_patch_tool_type"], "freeform");
        assert_eq!(response["models"][5]["supports_search_tool"], true);
        assert_eq!(
            response["models"][5]["supports_image_detail_original"],
            false
        );
        assert_eq!(response["models"][5]["input_modalities"], json!(["text"]));
        assert_eq!(
            response["models"][6]["supports_image_detail_original"],
            true
        );
        assert_eq!(
            response["models"][6]["input_modalities"],
            json!(["text", "image"])
        );
        assert_eq!(
            response["models"][7]["comp_hash"],
            "codexhub-anthropic-summary-v1"
        );
        assert_eq!(
            response["models"][8]["comp_hash"],
            "codexhub-anthropic-summary-v1"
        );
        assert_eq!(
            response["models"][8]["input_modalities"],
            json!(["text", "image"])
        );
    }

    #[test]
    fn configured_models_etag_is_stable_for_same_response() {
        let config = config(&["deepseek-v4-pro", "deepseek-v4-flash"]);

        let (response, etag) = configured_models_response_with_etag(&config);

        assert_eq!(response, configured_models_response(&config));
        assert_eq!(etag, configured_models_etag(&config));
        assert!(etag.starts_with("\"sha256:"));
        assert!(etag.ends_with('"'));
    }

    #[test]
    fn configured_models_etag_changes_when_visible_models_change() {
        let base_config = config(&["deepseek-v4-pro"]);
        let changed_config = config(&["deepseek-v4-pro", "deepseek-v4-flash"]);

        assert_ne!(
            configured_models_etag(&base_config),
            configured_models_etag(&changed_config)
        );
    }

    #[test]
    fn configured_models_response_skips_unknown_configured_model() {
        let config = config(&["custom-model"]);

        let response = configured_models_response(&config);
        assert!(response["models"].as_array().unwrap().is_empty());
    }

    #[test]
    fn configured_models_response_skips_hidden_catalog_model() {
        let config = config(&["codex-auto-review"]);

        let response = configured_models_response(&config);
        assert!(response["models"].as_array().unwrap().is_empty());
    }

    #[test]
    fn deepseek_models_preserve_apply_patch_tool_from_catalog() {
        let response = configured_models_response(&config(&["deepseek-v4-pro"]));
        let model = &response["models"][0];
        assert_eq!(model["apply_patch_tool_type"], "freeform");
        assert_eq!(model["supports_image_detail_original"], false);
        assert_eq!(model["input_modalities"], json!(["text"]));
        assert_eq!(model["web_search_tool_type"], "text");
        assert_eq!(model["supports_search_tool"], true);

        let vision_model =
            &configured_models_response(&config(&["deepseek-v4-flash"]))["models"][0];
        assert_eq!(vision_model["supports_image_detail_original"], true);
        assert_eq!(vision_model["input_modalities"], json!(["text", "image"]));
    }

    #[test]
    fn configured_models_response_returns_empty_when_no_models_configured() {
        let config = config(&[]);

        let response = configured_models_response(&config);
        assert!(response["models"].as_array().unwrap().is_empty());
    }

    #[test]
    fn catalog_model_visibility_requires_api_support_and_list_visibility() {
        assert!(is_catalog_model_visible(&json!({
            "supported_in_api": true,
            "visibility": "list"
        })));
        assert!(!is_catalog_model_visible(&json!({
            "supported_in_api": false,
            "visibility": "list"
        })));
        assert!(!is_catalog_model_visible(&json!({
            "supported_in_api": true,
            "visibility": "hide"
        })));
        assert!(!is_catalog_model_visible(&json!({
            "visibility": "list"
        })));
    }

    #[test]
    fn all_visible_catalog_models_declare_comp_hash() {
        let missing = catalog_models()
            .iter()
            .filter(|model| is_catalog_model_visible(model))
            .filter_map(|model| {
                let comp_hash = model
                    .get("comp_hash")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                comp_hash
                    .is_empty()
                    .then(|| model_slug(model).unwrap_or("<missing-slug>").to_string())
            })
            .collect::<Vec<_>>();

        assert!(missing.is_empty(), "models missing comp_hash: {missing:?}");
    }

    #[test]
    fn non_openai_comp_hashes_follow_protocol_families() {
        let comp_hash = |slug: &str| {
            catalog_models()
                .iter()
                .find(|model| model_slug(model) == Some(slug))
                .and_then(|model| model.get("comp_hash"))
                .and_then(Value::as_str)
                .expect("catalog model should declare comp_hash")
        };

        assert_eq!(comp_hash("grok-4.6"), "codexhub-grok-summary-v1");
        assert_eq!(comp_hash("deepseek-v4-pro"), "3000");
        assert_eq!(comp_hash("deepseek-v4-flash"), "3000");
        for slug in ["GLM-5.3", "GLM-5.3-Flash"] {
            assert_eq!(
                comp_hash(slug),
                "codexhub-anthropic-summary-v1",
                "model {slug}"
            );
        }
        assert_eq!(comp_hash("Opus-5.5"), "codexhub-anthropic-summary-v1");
        assert_eq!(comp_hash("Sonnet-5"), "codexhub-anthropic-summary-v1");

        assert_ne!(comp_hash("grok-4.6"), comp_hash("gpt-5.6-sol"));
        assert_ne!(comp_hash("deepseek-v4-pro"), comp_hash("gpt-5.5"));
        assert_ne!(comp_hash("Opus-5.5"), comp_hash("deepseek-v4-pro"));
    }

    #[test]
    fn codexhub_third_party_models_use_372k_context_window() {
        for slug in [
            "kimi-k3",
            "grok-4.6",
            "GLM-5.3",
            "GLM-5.3-Flash",
            "Opus-5.5",
            "Sonnet-5",
        ] {
            let model = catalog_models()
                .iter()
                .find(|model| model_slug(model) == Some(slug))
                .expect("catalog model should exist");

            assert_eq!(model["context_window"], 372_000, "model {slug}");
            assert_eq!(model["max_context_window"], 372_000, "model {slug}");
        }
    }

    #[test]
    fn kimi_model_uses_official_efforts_and_native_responses_tools() {
        let response = configured_models_response(&config(&["kimi-k3"]));
        let model = &response["models"][0];
        assert_eq!(model["slug"], "kimi-k3");
        assert_eq!(model["context_window"], 372_000);
        assert_eq!(model["max_context_window"], 372_000);
        assert_eq!(model["effective_context_window_percent"], 95);
        assert_eq!(model["default_reasoning_level"], "high");
        let efforts: Vec<_> = model["supported_reasoning_levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|effort| effort["effort"].as_str().unwrap())
            .collect();
        assert_eq!(efforts, ["low", "high", "max"]);
        assert_eq!(model["input_modalities"], json!(["text", "image"]));
        assert_eq!(model["shell_type"], "shell_command");
        assert_eq!(
            model["truncation_policy"],
            json!({"mode":"bytes", "limit":10000})
        );
        assert_eq!(model["support_verbosity"], false);
        assert_eq!(model["supports_reasoning_summaries"], true);
        assert_eq!(model["default_reasoning_summary"], "none");
        assert!(
            !model["base_instructions"]
                .as_str()
                .unwrap()
                .trim()
                .is_empty()
        );
        for slug in ["deepseek-v4-pro", "deepseek-v4-flash"] {
            let deepseek = catalog_models()
                .iter()
                .find(|model| model_slug(model) == Some(slug))
                .expect("DeepSeek catalog model should exist");
            assert_eq!(model["base_instructions"], deepseek["base_instructions"]);
        }
        assert_eq!(model["prefer_websockets"], false);
        assert_eq!(model["use_responses_lite"], false);
        assert_eq!(model["supports_search_tool"], false);
        assert_eq!(model["apply_patch_tool_type"], "freeform");
        assert_eq!(model["web_search_tool_type"], "text");
        assert_eq!(model["comp_hash"], "codexhub-kimi-summary-v1");
        assert!(
            visible_catalog_model_options()
                .iter()
                .any(|option| option.slug == "kimi-k3")
        );
        assert!(
            !visible_catalog_model_options()
                .iter()
                .any(|option| { matches!(option.slug.as_str(), "k3-256k" | "kimi-k3-256k") })
        );
    }

    #[test]
    fn deepseek_models_use_current_official_capabilities() {
        for (slug, display_name, description, priority) in [
            (
                "deepseek-v4-flash",
                "DeepSeek-V4-Flash",
                "Latest frontier agentic coding model.",
                1,
            ),
            (
                "deepseek-v4-pro",
                "DeepSeek-V4-Pro",
                "Most capable frontier agentic coding model.",
                2,
            ),
        ] {
            let model = catalog_models()
                .iter()
                .find(|model| model_slug(model) == Some(slug))
                .expect("DeepSeek catalog model should exist");

            assert_eq!(model["display_name"], display_name, "model {slug}");
            assert_eq!(model["description"], description, "model {slug}");
            assert_eq!(model["prefer_websockets"], false, "model {slug}");
            assert_eq!(model["use_responses_lite"], false, "model {slug}");
            assert_eq!(model["context_window"], 372_000, "model {slug}");
            assert_eq!(model["max_context_window"], 372_000, "model {slug}");
            assert_eq!(
                model["effective_context_window_percent"], 95,
                "model {slug}"
            );
            assert_eq!(model["comp_hash"], "3000", "model {slug}");
            assert_eq!(model["default_reasoning_level"], "high", "model {slug}");
            assert_eq!(model["minimal_client_version"], "0.144.0", "model {slug}");
            assert_eq!(model["priority"], priority, "model {slug}");
            assert_eq!(model["supports_search_tool"], true, "model {slug}");
            if slug == "deepseek-v4-flash" {
                assert_eq!(
                    model["supports_image_detail_original"], true,
                    "model {slug}"
                );
                assert_eq!(
                    model["input_modalities"],
                    json!(["text", "image"]),
                    "model {slug}"
                );
            } else {
                assert_eq!(
                    model["supports_image_detail_original"], false,
                    "model {slug}"
                );
                assert_eq!(model["input_modalities"], json!(["text"]), "model {slug}");
            }
            assert_eq!(
                model["availability_nux"]["message"],
                "不管你是贫穷还是富有, deepseek让所有人都感受到AI的乐趣, 人民的AI",
                "model {slug}"
            );
        }
    }

    #[test]
    fn gpt_lite_models_use_current_official_capabilities() {
        for (slug, priority, context_window) in [
            ("gpt-6.3-astra", 1, 272_000),
            ("gpt-6.2-sol", 1, 500_000),
            ("gpt-6.2-astra", 2, 272_000),
            ("gpt-6.1-sol", 1, 272_000),
            ("gpt-6-astra", 2, 272_000),
            ("gpt-6-sol", 3, 272_000),
            ("gpt-6-luna", 4, 272_000),
            ("gpt-5.6-sol", 5, 272_000),
            ("gpt-5.6-terra", 8, 272_000),
            ("gpt-5.6-luna", 9, 272_000),
        ] {
            let model = catalog_models()
                .iter()
                .find(|model| model_slug(model) == Some(slug))
                .expect("catalog model should exist");

            assert_eq!(model["context_window"], context_window, "model {slug}");
            assert_eq!(model["max_context_window"], 872_000, "model {slug}");
            assert_eq!(model["use_responses_lite"], true, "model {slug}");
            assert_eq!(model["shell_type"], "shell_command", "model {slug}");
            assert_eq!(
                model["supports_reasoning_summary_parameter"], true,
                "model {slug}"
            );
            assert_eq!(model["visibility"], "list", "model {slug}");
            assert_eq!(model["priority"], priority, "model {slug}");
        }
    }

    #[test]
    fn recent_gpt_models_preserve_official_capabilities_in_configured_response() {
        for (slug, display_name, minimum_version) in [
            ("gpt-6.1-sol", "GPT-6.1-Sol", "0.153.0"),
            ("gpt-6.2-sol", "GPT-6.2-Sol", "0.166.0"),
            ("gpt-6.2-astra", "GPT-6.2-Astra", "0.166.0"),
        ] {
            let catalog_model = catalog_models()
                .iter()
                .find(|model| model_slug(model) == Some(slug))
                .expect("catalog model should exist");
            let response = configured_models_response(&config(&[slug]));
            assert_eq!(response["models"].as_array().unwrap().len(), 1);
            let model = &response["models"][0];

            // User selection determines output priority; all official fields stay intact.
            let mut expected = catalog_model.clone();
            expected["priority"] = json!(0);
            assert_eq!(model, &expected, "model {slug}");

            assert_eq!(model["display_name"], display_name);
            assert_eq!(model["default_reasoning_level"], "low");
            let efforts = model["supported_reasoning_levels"]
                .as_array()
                .unwrap()
                .iter()
                .map(|level| level["effort"].as_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(efforts, ["low", "medium", "high", "xhigh", "max", "ultra"]);
            assert_eq!(model["minimal_client_version"], minimum_version);
            assert_eq!(model["comp_hash"], "3000");
            assert_eq!(model["prefer_websockets"], true);
            assert_eq!(model["tool_mode"], "code_mode_only");
            assert_eq!(model["apply_patch_tool_type"], "freeform");
            assert_eq!(model["supports_search_tool"], true);
            assert_eq!(model["web_search_tool_type"], "text_and_image");
            assert_eq!(model["input_modalities"], json!(["text", "image"]));
            assert_eq!(model["supports_image_detail_original"], true);
            assert_eq!(model["multi_agent_version"], "v2");
            assert_eq!(model["multi_agent_reasoning_effort"], "xhigh");
            assert!(model["model_messages"].is_object());
        }
    }

    #[test]
    fn gpt_6_3_astra_preserves_official_capabilities_in_configured_response() {
        let catalog_model = catalog_models()
            .iter()
            .find(|model| model_slug(model) == Some("gpt-6.3-astra"))
            .expect("gpt-6.3-astra should exist");
        let response = configured_models_response(&config(&["gpt-6.3-astra"]));
        assert_eq!(response["models"].as_array().unwrap().len(), 1);
        let model = &response["models"][0];

        let mut expected = catalog_model.clone();
        expected["priority"] = json!(0);
        assert_eq!(model, &expected);
        assert_eq!(model["display_name"], "GPT-6.3-Astra");
        assert_eq!(model["default_reasoning_level"], "low");
        let efforts = model["supported_reasoning_levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|level| level["effort"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            efforts,
            [
                "low",
                "medium",
                "high",
                "xhigh",
                "max",
                "ultra",
                "persistent"
            ]
        );
        assert_eq!(model["input_modalities"], json!(["text", "image", "audio"]));
        assert_eq!(model["minimal_client_version"], "0.177.0");
        assert_eq!(codex_compatibility_version(), "0.177.0");
        assert_eq!(model["comp_hash"], "3000");
        assert_eq!(model["prefer_websockets"], true);
        assert_eq!(model["tool_mode"], "code_mode_only");
        assert_eq!(model["apply_patch_tool_type"], "freeform");
        assert_eq!(model["supports_search_tool"], true);
        assert_eq!(model["web_search_tool_type"], "text_and_image");
        assert!(model["model_messages"].is_object());
    }

    #[test]
    fn gpt_5_5_remains_visible_and_older_models_are_removed() {
        let gpt_5_5 = catalog_models()
            .iter()
            .find(|model| model_slug(model) == Some("gpt-5.5"))
            .expect("gpt-5.5 should exist");
        assert_eq!(gpt_5_5["visibility"], "list");
        assert_eq!(gpt_5_5["shell_type"], "shell_command");
        assert_eq!(gpt_5_5["supports_reasoning_summary_parameter"], true);
        assert_eq!(gpt_5_5.get("availability_nux"), Some(&Value::Null));

        for slug in ["gpt-5.4", "gpt-5.4-mini"] {
            assert!(
                !catalog_models()
                    .iter()
                    .any(|model| model_slug(model) == Some(slug))
            );
        }
    }

    #[test]
    fn visible_catalog_model_options_returns_listable_api_models() {
        let options = visible_catalog_model_options();
        let slugs = options
            .iter()
            .map(|model| model.slug.as_str())
            .collect::<Vec<_>>();
        for expected in [
            "gpt-5.6-sol",
            "gpt-5.6-terra",
            "gpt-5.6-luna",
            "grok-4.6",
            "gpt-5.5",
            "gpt-6-astra",
            "gpt-6.1-sol",
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gpt-6.3-astra",
            "Opus-5.5",
            "Sonnet-5",
            "gpt-6-sol",
            "gpt-6-luna",
            "GLM-5.3",
            "GLM-5.3-Flash",
        ] {
            assert!(
                slugs.contains(&expected),
                "missing visible model {expected}"
            );
        }
        assert!(!slugs.contains(&"gpt-5.2"));
        assert!(!slugs.contains(&"Opus-4.8"));
        assert!(!slugs.contains(&"Sonnet-4.6"));
        assert!(
            options
                .iter()
                .all(|model| !model.slug.trim().is_empty() && !model.display_name.trim().is_empty())
        );
    }
}
