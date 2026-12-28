//! What a reply costs at Anthropic's list prices, in dollars. A gateway may have
//! its own rates, so this is an estimate.
//! From platform.claude.com/docs/en/about-claude/pricing, read 2026-12-28.

use serde_json::Value;

/// Model, then dollars per million tokens: input, output, cache read. A cache
/// write is 1.25 times the input price for 5 minutes and 2 times for an hour.
const PRICES: &[(&str, f64, f64, f64)] = &[
    ("fable-5-2", 8.0, 40.0, 0.20),
    ("fable-5-1", 10.0, 50.0, 0.25),
    ("fable-5", 10.0, 50.0, 1.0),
    ("opus-5-6", 4.0, 20.0, 0.20),
    ("opus-5-5", 4.0, 20.0, 0.20),
    ("opus-5", 5.0, 25.0, 0.50),
    ("opus-4-8", 5.0, 25.0, 0.50),
    ("opus-4-7", 5.0, 25.0, 0.50),
    ("opus-4-6", 5.0, 25.0, 0.50),
    ("opus-4-5", 5.0, 25.0, 0.50),
    ("sonnet-5-6", 2.0, 10.0, 0.10),
    ("sonnet-5-5", 2.0, 10.0, 0.10),
    ("sonnet-5", 2.0, 10.0, 0.20),
    ("sonnet-4-6", 3.0, 15.0, 0.30),
    ("haiku-5-5", 0.10, 0.50, 0.01),
    ("haiku-4-5", 1.0, 5.0, 0.10),
];
const WEB_SEARCH: f64 = 0.01;

/// None for a model that is not in the list: better no number than a wrong one.
pub fn cost(model: &str, usage: &Value) -> Option<f64> {
    let model = model.rsplit(['/', '.']).next()?.split('[').next()?;
    let model = model.strip_prefix("claude-")?;
    let (_, input, output, read) = *PRICES.iter().find(|p| {
        // A date may follow the name, another version number may not.
        model
            .strip_prefix(p.0)
            .is_some_and(|rest| rest.is_empty() || rest.strip_prefix('-').is_some_and(|d| d.len() >= 8))
    })?;
    let n = |v: &Value| v.as_f64().unwrap_or(0.0);
    let (fresh, out) = (n(&usage["input_tokens"]), n(&usage["output_tokens"]));
    let (hit, write) = (n(&usage["cache_read_input_tokens"]), n(&usage["cache_creation_input_tokens"]));
    let hour = n(&usage["cache_creation"]["ephemeral_1h_input_tokens"]).min(write);
    let mut sum = fresh * input + (write - hour) * input * 1.25 + hour * input * 2.0 + hit * read + out * output;
    if model.starts_with("haiku-5-5") && fresh + hit + write > 100_000.0 {
        sum *= 5.0;
    }
    if usage["speed"] == "fast" {
        sum *= 2.0;
    }
    if usage["inference_geo"] == "us" {
        sum *= 1.1;
    }
    Some(sum / 1e6 + n(&usage["server_tool_use"]["web_search_requests"]) * WEB_SEARCH)
}

#[cfg(test)]
mod tests {
    use super::cost;
    use serde_json::json;

    fn near(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    #[test]
    fn the_examples_on_the_pricing_page() {
        let u = json!({"input_tokens": 50_000, "output_tokens": 15_000});
        assert!(near(cost("claude-opus-5-6", &u), 0.50));
        let u = json!({"input_tokens": 10_000, "cache_read_input_tokens": 40_000, "output_tokens": 15_000});
        assert!(near(cost("claude-opus-5-6", &u), 0.348));
    }

    #[test]
    fn cache_writes_long_prompts_and_names() {
        let u = json!({"cache_creation_input_tokens": 1_000_000,
            "cache_creation": {"ephemeral_1h_input_tokens": 400_000}});
        assert!(near(cost("claude-opus-5-5", &u), 0.6 * 5.0 + 0.4 * 8.0));
        let u = json!({"input_tokens": 200_000});
        assert!(near(cost("claude-haiku-5-5", &u), 0.1));
        let u = json!({"input_tokens": 1_000_000});
        assert!(near(cost("claude-haiku-4-5-20251001", &u), 1.0));
        assert!(near(cost("us.anthropic.claude-opus-5[1m]", &u), 5.0));
        assert_eq!(cost("claude-opus-5-9", &u), None);
        assert_eq!(cost("gpt-5.6", &u), None);
    }
}
