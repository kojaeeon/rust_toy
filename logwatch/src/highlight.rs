use crate::config::HighlightConfig;
use anyhow::{Context, Result, bail};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use regex::{Regex, RegexBuilder};

pub const PACKAGE_COLOR: Color = Color::Rgb(102, 217, 204);
pub const KEYWORD_COLOR: Color = Color::Rgb(255, 175, 95);

/// Rules are compiled once. All ranges refer to original UTF-8 byte boundaries.
pub struct Highlighter {
    enabled: bool,
    exception: Regex,
    cause: Regex,
    code: Regex,
    package: Option<Regex>,
    keyword: Option<Regex>,
}
impl Default for Highlighter {
    fn default() -> Self {
        Self::new(&HighlightConfig::default()).expect("valid built-in highlight rules")
    }
}
impl Highlighter {
    pub fn new(config: &HighlightConfig) -> Result<Self> {
        let mut packages = vec![];
        for package in &config.packages {
            let package = package.trim().trim_end_matches('.');
            if package.is_empty()
                || !package.split('.').all(|part| {
                    !part.is_empty()
                        && part
                            .chars()
                            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
                })
            {
                bail!("highlight.packages must contain Java package names, such as com.example")
            }
            packages.push(regex::escape(package));
        }
        let package = if packages.is_empty() {
            None
        } else {
            Some(
                Regex::new(&format!(
                    r"\bat\s+(?:[^\s/]*/)*?(?P<frame>(?:{})\.[^\s(]+\([^\r\n)]*\))",
                    packages.join("|")
                ))
                .context("Invalid highlight.packages")?,
            )
        };
        let keywords: Vec<_> = config
            .keywords
            .iter()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(regex::escape)
            .collect();
        let keyword = if keywords.is_empty() {
            None
        } else {
            Some(
                RegexBuilder::new(&keywords.join("|"))
                    .case_insensitive(true)
                    .build()
                    .context("Invalid highlight.keywords")?,
            )
        };
        Ok(Self {
            enabled: config.enabled,
            exception: Regex::new(
                r"\b(?:[A-Za-z_$][A-Za-z0-9_$]*\.)*(?:[A-Z_$][A-Za-z0-9_$]*)?(?:Exception|Error)\b",
            )?,
            cause: Regex::new(r"\bCaused by:")?,
            code: Regex::new(
                r"(?i)\b(?:SQLState(?:\s*[:=]\s*|\s+)[0-9A-Z]{5}\b|SQLCODE\s*[:=]\s*-?[0-9]+\b|ORA-[0-9]{5}\b)",
            )?,
            package,
            keyword,
        })
    }
    /// Overlay Java signals on existing SQL/XML styles without changing text.
    pub fn apply(&self, base: Line<'static>) -> Line<'static> {
        if !self.enabled {
            return base;
        }
        let text: String = base
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        let mut ranges = Vec::new();
        let bold = Modifier::BOLD;
        if let Some(keyword) = &self.keyword {
            for m in keyword.find_iter(&text) {
                ranges.push((
                    m.start(),
                    m.end(),
                    1,
                    Style::default().fg(KEYWORD_COLOR).add_modifier(bold),
                ));
            }
        }
        for m in self.exception.find_iter(&text) {
            ranges.push((
                m.start(),
                m.end(),
                3,
                Style::default().fg(Color::LightRed).add_modifier(bold),
            ));
        }
        if let Some(package) = &self.package {
            for c in package.captures_iter(&text) {
                let m = c.name("frame").expect("frame capture");
                ranges.push((
                    m.start(),
                    m.end(),
                    2,
                    Style::default().fg(PACKAGE_COLOR).add_modifier(bold),
                ));
            }
        }
        for regex in [&self.cause, &self.code] {
            for m in regex.find_iter(&text) {
                ranges.push((
                    m.start(),
                    m.end(),
                    4,
                    Style::default().fg(Color::Yellow).add_modifier(bold),
                ));
            }
        }
        if ranges.is_empty() {
            return base;
        }
        let mut boundaries = vec![0, text.len()];
        let mut offset = 0;
        for span in &base.spans {
            offset += span.content.len();
            boundaries.push(offset);
        }
        for &(start, end, _, _) in &ranges {
            boundaries.extend([start, end]);
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut spans = vec![];
        let mut span_index = 0;
        let mut span_end = base.spans.first().map_or(0, |s| s.content.len());
        for window in boundaries.windows(2) {
            let (start, end) = (window[0], window[1]);
            while span_index + 1 < base.spans.len() && start >= span_end {
                span_index += 1;
                span_end += base.spans[span_index].content.len();
            }
            let mut style = base
                .spans
                .get(span_index)
                .map_or(base.style, |s| base.style.patch(s.style));
            if let Some((_, _, _, overlay)) = ranges
                .iter()
                .filter(|(a, b, _, _)| *a <= start && *b >= end)
                .max_by_key(|(_, _, priority, _)| priority)
            {
                style = style.patch(*overlay);
            }
            spans.push(Span::styled(text[start..end].to_string(), style));
        }
        Line::from(spans).style(base.style)
    }
}
