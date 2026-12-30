//! Port of DebridStreamTemplateEngine.kt.
use std::collections::HashMap;

/// Kotlin `Any?` template values (`DebridTemplateBytes` = `Bytes`).
#[derive(Clone, Debug, PartialEq)]
pub enum TemplateValue {
    Null,
    Bool(bool),
    Int(i64),
    Text(String),
    List(Vec<TemplateValue>),
    Bytes(i64),
}

pub type TemplateValues = HashMap<&'static str, TemplateValue>;

#[derive(Default)]
pub struct DebridStreamTemplateEngine;

impl DebridStreamTemplateEngine {
    pub fn render(&self, template: &str, values: &TemplateValues) -> String {
        let chars: Vec<char> = template.chars().collect();
        let mut out = String::new();
        let mut index = 0;
        while index < chars.len() {
            let Some(start) = chars[index..].iter().position(|c| *c == '{').map(|p| p + index) else {
                out.extend(&chars[index..]);
                break;
            };
            out.extend(&chars[index..start]);
            let Some(end) = find_placeholder_end(&chars, start + 1) else {
                out.extend(&chars[start..]);
                break;
            };
            out.push_str(&self.render_expression(&chars[start + 1..end], values));
            index = end + 1;
        }
        out
    }

    fn render_expression(&self, expression: &[char], values: &TemplateValues) -> String {
        if let Some(bracket) = find_top_level_char(expression, '[') {
            if expression.last() == Some(&']') {
                let condition = &expression[..bracket];
                let (yes, no) = parse_branches(&expression[bracket + 1..expression.len() - 1]);
                let selected = if evaluate_condition(condition, values) { yes } else { no };
                return self.render(&selected, values);
            }
        }
        let tokens = split_ops(expression);
        let Some(first) = tokens.first() else { return String::new() };
        let mut value = values.get(first.as_str()).cloned().unwrap_or(TemplateValue::Null);
        for op in &tokens[1..] {
            value = apply_transform(value, op);
        }
        value_to_text(&value)
    }
}

fn evaluate_condition(expression: &[char], values: &TemplateValues) -> bool {
    let tokens: Vec<String> = split_ops(expression).into_iter().filter(|t| !t.trim().is_empty()).collect();
    if tokens.is_empty() {
        return false;
    }
    let mut groups: Vec<Vec<bool>> = Vec::new();
    let mut current: Vec<bool> = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        match tokens[index].as_str() {
            "or" => {
                groups.push(std::mem::take(&mut current));
                index += 1;
            }
            "and" => index += 1,
            field => {
                index += 1;
                let mut ops = Vec::new();
                while index < tokens.len() && tokens[index] != "and" && tokens[index] != "or" && !is_field_path(&tokens[index]) {
                    ops.push(tokens[index].as_str());
                    index += 1;
                }
                current.push(evaluate_single_condition(values.get(field).unwrap_or(&TemplateValue::Null), &ops));
            }
        }
    }
    groups.push(current);
    groups.iter().any(|group| !group.is_empty() && group.iter().all(|v| *v))
}

fn evaluate_single_condition(value: &TemplateValue, ops: &[&str]) -> bool {
    if ops.is_empty() {
        return is_truthy(value);
    }
    let mut result = false;
    let mut has_result = false;
    for &op in ops {
        if op == "exists" {
            result = exists(value);
        } else if op == "istrue" {
            if !has_result {
                result = as_boolean(value) == Some(true);
            }
        } else if op == "isfalse" {
            result = if has_result { !result } else { as_boolean(value) == Some(false) };
        } else if let Some(rest) = op.strip_prefix("~=").or_else(|| op.strip_prefix('~')) {
            result = contains_text(value, rest.trim());
        } else if let Some(rest) = op.strip_prefix('=') {
            result = equals_text(value, rest.trim());
        } else if let Some(rest) = op.strip_prefix(">=") {
            result = compare_number(value, rest, |l, r| l >= r);
        } else if let Some(rest) = op.strip_prefix("<=") {
            result = compare_number(value, rest, |l, r| l <= r);
        } else if let Some(rest) = op.strip_prefix('>') {
            result = compare_number(value, rest, |l, r| l > r);
        } else if let Some(rest) = op.strip_prefix('<') {
            result = compare_number(value, rest, |l, r| l < r);
        } else {
            continue;
        }
        has_result = true;
    }
    result
}

fn apply_transform(value: TemplateValue, op: &str) -> TemplateValue {
    use TemplateValue::{List, Text};
    if op == "title" {
        Text(title_cased(&value_to_text(&value)))
    } else if op == "lower" {
        Text(value_to_text(&value).to_lowercase())
    } else if op == "upper" {
        Text(value_to_text(&value).to_uppercase())
    } else if op == "bytes" {
        Text(as_number(&value).map(format_bytes).unwrap_or_default())
    } else if op == "time" {
        Text(as_number(&value).map(format_time).unwrap_or_default())
    } else if op.starts_with("join(") {
        let separator = parse_args(op).into_iter().next().unwrap_or_else(|| ", ".to_string());
        match &value {
            List(items) => Text(join_non_blank(items, &separator)),
            other => Text(value_to_text(other)),
        }
    } else if op.starts_with("replace(") {
        let args = parse_args(op);
        if args.len() < 2 {
            Text(value_to_text(&value))
        } else {
            Text(value_to_text(&value).replace(&args[0], &args[1]))
        }
    } else {
        value
    }
}

fn find_placeholder_end(text: &[char], start: usize) -> Option<usize> {
    let mut quote: Option<char> = None;
    for index in start..text.len() {
        let c = text[index];
        if let Some(q) = quote {
            if c == q && (index == 0 || text[index - 1] != '\\') {
                quote = None;
            }
        } else {
            match c {
                '\'' | '"' => quote = Some(c),
                '}' => return Some(index),
                _ => {}
            }
        }
    }
    None
}

/// Walks characters outside quotes; `visit(index, char, paren_depth)` returns true to stop there.
fn scan(text: &[char], mut visit: impl FnMut(usize, char, usize) -> bool) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut depth = 0usize;
    for (index, &c) in text.iter().enumerate() {
        if let Some(q) = quote {
            if c == q && (index == 0 || text[index - 1] != '\\') {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if !matches!(c, '\'' | '"') && visit(index, c, depth) {
            return Some(index);
        }
    }
    None
}

fn find_top_level_char(text: &[char], target: char) -> Option<usize> {
    scan(text, |_, c, depth| c == target && c != '(' && c != ')' && depth == 0)
}

fn split_ops(text: &[char]) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut start = 0;
    let trimmed = |from: usize, to: usize| text[from..to].iter().collect::<String>().trim().to_string();
    scan(text, |index, c, depth| {
        if index >= start && c == ':' && depth == 0 && text.get(index + 1) == Some(&':') {
            tokens.push(trimmed(start, index));
            start = index + 2;
        }
        false
    });
    tokens.push(trimmed(start, text.len()));
    tokens.retain(|t| !t.is_empty());
    tokens
}

fn parse_branches(text: &[char]) -> (String, String) {
    let mut quote: Option<char> = None;
    for (index, &c) in text.iter().enumerate() {
        if let Some(q) = quote {
            if c == q && (index == 0 || text[index - 1] != '\\') {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '|' if text.get(index + 1) == Some(&'|') => return (parse_quoted(&text[..index]), parse_quoted(&text[index + 2..])),
            _ => {}
        }
    }
    (parse_quoted(text), String::new())
}

fn parse_args(op: &str) -> Vec<String> {
    let (Some(start), Some(end)) = (op.find('('), op.rfind(')')) else { return Vec::new() };
    if end <= start {
        return Vec::new();
    }
    let body: Vec<char> = op[start + 1..end].chars().collect();
    let mut args = Vec::new();
    let mut quote: Option<char> = None;
    let mut arg_start = 0;
    for (index, &c) in body.iter().enumerate() {
        if let Some(q) = quote {
            if c == q && (index == 0 || body[index - 1] != '\\') {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            ',' => {
                args.push(parse_quoted(&body[arg_start..index]));
                arg_start = index + 1;
            }
            _ => {}
        }
    }
    args.push(parse_quoted(&body[arg_start..]));
    args
}

fn parse_quoted(raw: &[char]) -> String {
    let text: String = raw.iter().collect();
    let trimmed = text.trim();
    let unquoted = if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"')) || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    unquoted.replace("\\n", "\n").replace("\\\"", "\"").replace("\\'", "'").replace("\\\\", "\\")
}

fn is_field_path(value: &str) -> bool {
    value.starts_with("stream.") || value.starts_with("service.") || value.starts_with("addon.")
}

fn exists(value: &TemplateValue) -> bool {
    match value {
        TemplateValue::Null => false,
        TemplateValue::Text(text) => !text.trim().is_empty(),
        TemplateValue::List(items) => !items.is_empty(),
        _ => true,
    }
}

fn is_truthy(value: &TemplateValue) -> bool {
    match value {
        TemplateValue::Bool(v) => *v,
        TemplateValue::Bytes(v) | TemplateValue::Int(v) => *v != 0,
        other => exists(other),
    }
}

fn as_boolean(value: &TemplateValue) -> Option<bool> {
    match value {
        TemplateValue::Bool(v) => Some(*v),
        TemplateValue::Text(v) => v.parse::<bool>().ok(),
        _ => None,
    }
}

fn as_number(value: &TemplateValue) -> Option<f64> {
    match value {
        TemplateValue::Int(v) | TemplateValue::Bytes(v) => Some(*v as f64),
        TemplateValue::Text(v) => v.trim().parse().ok(),
        _ => None,
    }
}

fn compare_number(value: &TemplateValue, raw_target: &str, compare: impl Fn(f64, f64) -> bool) -> bool {
    match (as_number(value), raw_target.trim().parse::<f64>().ok()) {
        (Some(left), Some(right)) => compare(left, right),
        _ => false,
    }
}

fn equals_text(value: &TemplateValue, target: &str) -> bool {
    let target = target.to_lowercase();
    match value {
        TemplateValue::List(items) => items.iter().any(|i| value_to_text(i).trim().to_lowercase() == target),
        other => value_to_text(other).trim().to_lowercase() == target,
    }
}

fn contains_text(value: &TemplateValue, target: &str) -> bool {
    let target = target.to_lowercase();
    match value {
        TemplateValue::List(items) => items.iter().any(|i| value_to_text(i).to_lowercase().contains(&target)),
        other => value_to_text(other).to_lowercase().contains(&target),
    }
}

fn join_non_blank(items: &[TemplateValue], separator: &str) -> String {
    items.iter().map(value_to_text).filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join(separator)
}

fn value_to_text(value: &TemplateValue) -> String {
    match value {
        TemplateValue::Null => String::new(),
        TemplateValue::List(items) => join_non_blank(items, ", "),
        TemplateValue::Bytes(v) => format_bytes(*v as f64),
        TemplateValue::Bool(v) => v.to_string(),
        TemplateValue::Int(v) => v.to_string(),
        TemplateValue::Text(v) => v.clone(),
    }
}

fn title_cased(value: &str) -> String {
    static SPACES: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"[ \t\n\x0B\x0C\r]+").expect("fixed pattern"));
    SPACES
        .split(value)
        .map(|word| {
            let lower = word.to_lowercase();
            let mut chars = lower.chars();
            match chars.next() {
                Some(c) => c.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_bytes(value: f64) -> String {
    let bytes = value.abs();
    if bytes < 1024.0 {
        return format!("{} B", value as i64);
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut current = bytes;
    let mut unit = 0usize;
    current /= 1024.0;
    while current >= 1024.0 && unit < units.len() - 1 {
        current /= 1024.0;
        unit += 1;
    }
    let signed = if value < 0.0 { -current } else { current };
    if signed >= 10.0 || signed % 1.0 == 0.0 {
        format!("{} {}", signed as i64, units[unit])
    } else {
        let tenths = (signed * 10.0).round() as i64;
        format!("{}.{} {}", tenths / 10, (tenths % 10).abs(), units[unit])
    }
}

fn format_time(value: f64) -> String {
    let seconds = value as i64;
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let remaining = seconds % 60;
    if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m {remaining}s")
    } else {
        format!("{remaining}s")
    }
}
