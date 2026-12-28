//! What a reply would cost at API list prices: a measure of how much work it
//! was, not a bill, since a subscription pays by the plan window.
//!
//! From <https://platform.claude.com/docs/en/about-claude/pricing>, read on
//! [`AS_OF`]. A model missing here is counted as unpriced, never guessed.

use super::scan::Usage;

pub const AS_OF: &str = "2026-12-28";

/// Dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Price {
    input: f64,
    write_5m: f64,
    write_1h: f64,
    read: f64,
    output: f64,
}

const fn price(input: f64, write_5m: f64, write_1h: f64, read: f64, output: f64) -> Price {
    Price {
        input,
        write_5m,
        write_1h,
        read,
        output,
    }
}

/// By what follows `claude-` in the model's id, a snapshot date aside.
const PRICES: &[(&str, Price)] = &[
    ("fable-5-2", price(8.0, 10.0, 16.0, 0.20, 40.0)),
    ("fable-5-1", price(10.0, 12.5, 20.0, 0.25, 50.0)),
    ("fable-5", price(10.0, 12.5, 20.0, 1.0, 50.0)),
    ("opus-5-6", price(4.0, 5.0, 8.0, 0.20, 20.0)),
    ("opus-5-5", price(4.0, 5.0, 8.0, 0.20, 20.0)),
    ("opus-5", price(5.0, 6.25, 10.0, 0.50, 25.0)),
    ("opus-4-8", price(5.0, 6.25, 10.0, 0.50, 25.0)),
    ("opus-4-7", price(5.0, 6.25, 10.0, 0.50, 25.0)),
    ("opus-4-6", price(5.0, 6.25, 10.0, 0.50, 25.0)),
    ("opus-4-5", price(5.0, 6.25, 10.0, 0.50, 25.0)),
    ("sonnet-5-6", price(2.0, 2.5, 4.0, 0.10, 10.0)),
    ("sonnet-5-5", price(2.0, 2.5, 4.0, 0.10, 10.0)),
    ("sonnet-5", price(2.0, 2.5, 4.0, 0.20, 10.0)),
    ("sonnet-4-6", price(3.0, 3.75, 6.0, 0.30, 15.0)),
    ("sonnet-4-5", price(3.0, 3.75, 6.0, 0.30, 15.0)),
    ("sonnet-4", price(3.0, 3.75, 6.0, 0.30, 15.0)),
    ("haiku-4-5", price(1.0, 1.25, 2.0, 0.10, 5.0)),
];

/// Haiku 5.5 is priced by the prompt's length.
const HAIKU_5_5: (Price, Price) = (
    price(0.10, 0.125, 0.20, 0.01, 0.50),
    price(0.50, 0.625, 1.0, 0.05, 2.50),
);
const HAIKU_5_5_LONG: u64 = 100_000;

fn find(model: &str, prompt: u64) -> Option<Price> {
    let id = model.split('[').next()?.strip_prefix("claude-")?;
    let id = match id.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => id,
    };
    if id == "haiku-5-5" {
        let (short, long) = HAIKU_5_5;
        return Some(if prompt > HAIKU_5_5_LONG { long } else { short });
    }
    PRICES.iter().find(|(name, _)| *name == id).map(|(_, p)| *p)
}

/// `None` for a model without a price here.
pub fn cost(model: &str, u: &Usage) -> Option<f64> {
    let (write_5m, write_1h) = u.writes();
    let p = find(
        model,
        u.input_tokens + write_5m + write_1h + u.cache_read_input_tokens,
    )?;
    let sum = u.input_tokens as f64 * p.input
        + write_5m as f64 * p.write_5m
        + write_1h as f64 * p.write_1h
        + u.cache_read_input_tokens as f64 * p.read
        + u.output_tokens as f64 * p.output;
    Some(sum / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::scan::CacheCreation;

    #[test]
    fn each_kind_of_token_has_its_own_price() {
        let u = Usage {
            input_tokens: 1_000_000,
            cache_read_input_tokens: 1_000_000,
            cache_creation: Some(CacheCreation {
                ephemeral_5m_input_tokens: 1_000_000,
                ephemeral_1h_input_tokens: 1_000_000,
            }),
            output_tokens: 1_000_000,
            ..Usage::default()
        };
        assert!((cost("claude-opus-5-6", &u).unwrap() - 37.2).abs() < 1e-9);
        assert_eq!(
            cost("claude-opus-5-6[1m]", &u),
            cost("claude-opus-5-6-20261101", &u)
        );
    }

    #[test]
    fn a_long_prompt_costs_haiku_more() {
        let short = Usage {
            input_tokens: 100_000,
            ..Usage::default()
        };
        let long = Usage {
            input_tokens: 200_000,
            ..Usage::default()
        };
        assert!((cost("claude-haiku-5-5", &short).unwrap() - 0.01).abs() < 1e-9);
        assert!((cost("claude-haiku-5-5", &long).unwrap() - 0.1).abs() < 1e-9);
    }

    #[test]
    fn a_model_without_a_price_is_not_guessed() {
        assert_eq!(cost("claude-opus-9", &Usage::default()), None);
        assert_eq!(cost("gemini", &Usage::default()), None);
    }
}
