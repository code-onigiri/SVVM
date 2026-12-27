use crate::document::TextDecoration;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordSet {
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default = "enabled")]
    pub ignore_case: bool,
}

fn enabled() -> bool { true }
impl Default for WordSet {
    fn default() -> Self {
        Self { enabled: true, from: String::new(), to: String::new(), regex: false, ignore_case: true }
    }
}

static RULE_LOADER: std::sync::OnceLock<fn() -> Vec<WordSet>> = std::sync::OnceLock::new();

pub fn set_rule_loader(load: fn() -> Vec<WordSet>) {
    RULE_LOADER.set(load).expect("caption replacement loader already configured");
}

pub(super) fn configured_rules() -> &'static [WordSet] {
    static RULES: std::sync::OnceLock<Vec<WordSet>> = std::sync::OnceLock::new();
    let Some(load) = RULE_LOADER.get() else { return &[] };
    RULES.get_or_init(load)
}

pub fn configured(text: &str, decorations: &[TextDecoration]) -> (String, Vec<TextDecoration>) {
    let (text, decorations, _) = apply(text, decorations, configured_rules());
    (text, decorations)
}

pub(crate) fn apply(text: &str, decorations: &[TextDecoration], rules: &[WordSet]) -> (String, Vec<TextDecoration>, bool) {
    let mut text = text.to_owned();
    let mut changed = false;
    let mut decorations = decorations.to_vec();
    for rule in rules.iter().filter(|rule| rule.enabled && !rule.from.is_empty()) {
        let pattern = if rule.regex { rule.from.clone() } else { regex::escape(&rule.from) };
        let Ok(regex) = RegexBuilder::new(&pattern).case_insensitive(rule.ignore_case).build() else { continue };
        let next = regex_replace(&regex, &text, &rule.to, rule.regex, &mut decorations);
        changed |= next != text;
        text = next;
    }
    decorations.retain(|range| range.length > 0);
    for index in 0..decorations.len().saturating_sub(1) {
        let overlap = decorations[index].start.saturating_add(decorations[index].length)
            .saturating_sub(decorations[index + 1].start);
        if overlap > 0 {
            decorations[index + 1].start = decorations[index + 1].start.saturating_add(overlap);
            decorations[index + 1].length = decorations[index + 1].length.saturating_sub(overlap);
        }
    }
    decorations.retain(|range| range.length > 0);
    (text, decorations, changed)
}

fn regex_replace(regex: &Regex, text: &str, to: &str, expand: bool, decorations: &mut [TextDecoration]) -> String {
    let mut output = String::with_capacity(text.len());
    let mut byte_pos = 0;
    let mut output_units = 0;
    let template = expand.then(|| to.replace("$&", "$0"));
    for captures in regex.captures_iter(text) {
        let matched = captures.get(0).expect("capture zero always exists");
        let gap = &text[byte_pos..matched.start()];
        output.push_str(gap);
        output_units += gap.encode_utf16().count();
        let start = output.len();
        if let Some(template) = &template {
            captures.expand(template, &mut output);
        } else {
            output.push_str(to);
        }
        let new_len = output[start..].encode_utf16().count();
        let old_len = matched.as_str().encode_utf16().count();
        let remap = |pos: usize| {
            if pos <= output_units { pos }
            else { output_units + new_len + pos.saturating_sub(output_units + old_len) }
        };
        for range in decorations.iter_mut() {
            let end = remap(range.start.saturating_add(range.length));
            range.start = remap(range.start);
            range.length = end - range.start;
        }
        output_units += new_len;
        byte_pos = matched.end();
    }
    output.push_str(&text[byte_pos..]);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_ordered_literal_and_regex_rules_with_utf16_decoration_remapping() {
        let rules = [
            WordSet { from: "abc".into(), to: "𠮷".into(), ..Default::default() },
            WordSet { from: r"(𠮷)(\d+)".into(), to: "${1}-$2-$&".into(), regex: true, ..Default::default() },
        ];
        let decorations = [TextDecoration { start: 0, length: 5, bold: true, ..Default::default() }];
        let (text, ranges, _) = apply("ABC123!", &decorations, &rules);
        assert_eq!(text, "𠮷-123-𠮷123!");
        assert_eq!(ranges[0].length, 12);
        let tail = [TextDecoration { start: 4, length: 1, bold: true, ..Default::default() }];
        let (_, ranges, _) = apply("xxYYz", &tail, &[WordSet { from: "x".into(), to: "abc".into(), ..Default::default() }]);
        assert_eq!((ranges[0].start, ranges[0].length), (8, 1));
        assert_eq!(apply("$1", &[], &[WordSet { from: "$".into(), to: "cash".into(), regex: false, ignore_case: false, ..Default::default() }]).0, "cash1");
        let deleted = [WordSet { from: "𠮷".into(), to: String::new(), ..Default::default() }];
        let styled = [TextDecoration { start: 0, length: 2, bold: true, ..Default::default() }];
        let (text, ranges, _) = apply("𠮷a𠮷", &styled, &deleted);
        assert_eq!(text, "a");
        assert!(ranges.is_empty());
        assert_eq!(apply("plain", &[], &[]).0, "plain");
        let (tagged, _, changed) = apply(
            "RED x", &[], &[WordSet { from: "RED".into(), to: "<#ff0000>".into(), ..Default::default() }],
        );
        assert!(changed);
        assert_eq!(crate::caption_tags::parse(&tagged, None, &[]).unwrap().text, " x");
    }
}
