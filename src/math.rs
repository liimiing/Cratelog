//! Translate the reader's music/TeX subset. Fenced and inline code stay verbatim.
use regex::{Captures, Regex};
use std::sync::LazyLock;
static SPAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)~~~.*?~~~|```.*?```|`[^`\n]*`|\$\$(.+?)\$\$|\$([^$\n]+)\$|\\\((.+?)\\\)|\\\[(.+?)\\\]").unwrap()
});
static COMMAND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\([a-zA-Z]+)\b").unwrap());
static BRACED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\(text|mathrm|operatorname|dot|bar|underline|hat|sqrt)\{([^{}]*)\}").unwrap()
});
static FRACTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\frac\{([^{}]*)\}\{([^{}]*)\}").unwrap());
static INDEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([\^_])(?:\{([^{}]*)\}|([A-Za-z0-9]))").unwrap());
fn convert(s: &str) -> String {
    let mut out = COMMAND
        .replace_all(s, |m: &Captures| {
            match &m[1] {
                "flat" => "♭",
                "sharp" => "♯",
                "natural" => "♮",
                "times" => "×",
                "cdot" => "·",
                "pm" => "±",
                "leq" => "≤",
                "geq" => "≥",
                "neq" => "≠",
                "infty" => "∞",
                "alpha" => "α",
                "beta" => "β",
                "pi" => "π",
                "rightarrow" => "→",
                "sum" => "∑",
                "Delta" => "Δ",
                _ => &m[0],
            }
            .to_string()
        })
        .into_owned();
    for _ in 0..8 {
        let prev = out.clone();
        out = BRACED
            .replace_all(&out, |m: &Captures| {
                let ch = match &m[1] {
                    "dot" => '\u{307}',
                    "hat" => '\u{302}',
                    "bar" => '\u{304}',
                    "underline" => '\u{332}',
                    "sqrt" => return format!("√({})", &m[2]),
                    _ => return m[2].to_string(),
                };
                m[2].chars().flat_map(|c| [c, ch]).collect()
            })
            .into_owned();
        out = FRACTION.replace_all(&out, "($1)/($2)").into_owned();
        if out == prev {
            break;
        }
    }
    INDEX
        .replace_all(&out, |m: &Captures| {
            let symbols = if &m[1] == "^" {
                "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿⁱˣ"
            } else {
                "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₙᵢₓ"
            };
            let body = m.get(2).or_else(|| m.get(3)).unwrap().as_str();
            body.chars()
                .map(|c| {
                    "0123456789+-=()nix"
                        .chars()
                        .position(|v| v == c)
                        .and_then(|i| symbols.chars().nth(i))
                })
                .collect::<Option<String>>()
                .unwrap_or_else(|| m[0].to_string())
        })
        .into_owned()
}
pub fn render(source: &str) -> String {
    SPAN.replace_all(source, |m: &Captures| {
        if let Some(body) = m.iter().skip(1).flatten().next() {
            convert(body.as_str())
        } else {
            m[0].to_string()
        }
    })
    .into_owned()
}
#[cfg(test)]
mod tests {
    #[test]
    fn music() {
        assert_eq!(
            super::render(r"$\underline{\text{Re}}$ $\dot{\text{Ma}}$ $\flat$ $\sharp$F `$\flat$`"),
            "R\u{332}e\u{332} M\u{307}a\u{307} ♭ ♯F `$\\flat$`"
        );
    }
}
