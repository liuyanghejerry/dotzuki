//! Comment-preserving surgical updater for `types: [...]` and
//! `type_chart: [...]` inside an existing `rules.ron` buffer.
//!
//! Uses a single shared byte-level RON scanner (ordinary strings with escapes,
//! raw strings `r(#*)"..."(#*)`, `//` line comments, nested `/* ... */` block
//! comments) so spans remain exact across all Unicode and raw-string inputs.
//! Zero `unsafe`, `no_std`-clean.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::model::{LoadError, Rational, Ruleset, TypeChartEntry};

const DEFAULT_RULES_RON_TEMPLATE: &str = r#"// rules.ron — declarative battle rules in the dotzuki-rules vocabulary.
Ruleset(
    stats: ["hp", "attack", "defense", "speed"],
    types: ["Fire", "Ice", "Lightning", "Light", "Dark", "None"],
    resources: ["mp"],
    type_chart: [
        ( atk: "Fire",      def: "Ice",   mult: [2, 1] ),
        ( atk: "Ice",       def: "Fire",  mult: [1, 2] ),
        ( atk: "Light",     def: "Dark",  mult: [2, 1] ),
        ( atk: "Dark",      def: "Light", mult: [2, 1] ),
    ],
    effects: [],
)
"#;

/// Recovered top-level header metadata from a `Ruleset(...)` buffer whose full
/// deserialization failed (e.g. due to a schema error inside `effects: [...]`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RulesetHeaderFallback {
    pub stats: Vec<String>,
    pub types: Vec<String>,
    pub resources: Vec<String>,
    pub type_chart: Vec<TypeChartEntry>,
    pub unparsed_type_entries: usize,
    pub unparsed_type_chart_entries: usize,
}

/// Rewrite `types: [...]` and `type_chart: [...]` inside `existing_ron` while
/// preserving comments (both outside and inside those arrays), `stats`,
/// `resources`, and `effects: [...]`.
///
/// Refuses to rewrite malformed RON, silently discard comments attached to
/// deleted/reordered entries, or return corrupted output (always re-parses the
/// final result via [`Ruleset::from_ron`] before returning `Ok`).
pub fn update_type_chart_in_ron(
    existing_ron: &str,
    types: &[String],
    edges: &[TypeChartEntry],
) -> Result<String, LoadError> {
    if !existing_ron.trim().is_empty() {
        Ruleset::from_ron(existing_ron).map_err(|err| {
            LoadError::Ron(format!(
                "Refusing to rewrite rules.ron: existing file has unparseable RON syntax or schema ({err}). Fix the error in rules.ron first."
            ))
        })?;
    }

    for edge in edges {
        if edge.mult.den == 0 {
            return Err(LoadError::BadChance(edge.mult.num, edge.mult.den));
        }
    }

    let base = if existing_ron.trim().is_empty() {
        DEFAULT_RULES_RON_TEMPLATE
    } else {
        existing_ron
    };

    let formatted_types = format!(
        "types: [{}]",
        types
            .iter()
            .map(|t| ron_quote(t))
            .collect::<Vec<_>>()
            .join(", ")
    );

    let non_neutral: Vec<&TypeChartEntry> =
        edges.iter().filter(|e| e.mult.num != e.mult.den).collect();
    let max_atk = non_neutral
        .iter()
        .map(|e| ron_quote(&e.atk).len())
        .max()
        .unwrap_or(4);
    let max_def = non_neutral
        .iter()
        .map(|e| ron_quote(&e.def).len())
        .max()
        .unwrap_or(4);

    let formatted_chart = if non_neutral.is_empty() {
        "type_chart: []".to_string()
    } else {
        let mut lines = Vec::with_capacity(non_neutral.len() + 2);
        lines.push("type_chart: [".to_string());
        for e in &non_neutral {
            let a = pad_right(&format!("{},", ron_quote(&e.atk)), max_atk + 2);
            let d = pad_right(&format!("{},", ron_quote(&e.def)), max_def + 2);
            lines.push(format!(
                "        ( atk: {a} def: {d} mult: [{}, {}] ),",
                e.mult.num, e.mult.den
            ));
        }
        lines.push("    ]".to_string());
        lines.join("\n")
    };

    let mut out = base.to_string();
    match patch_types_in_ron(&out, types)? {
        Some(updated) => out = updated,
        None => out = insert_field_at_struct_top(&out, &formatted_types)?,
    }

    match patch_type_chart_in_ron(
        &out,
        types,
        &non_neutral,
        &formatted_chart,
        max_atk,
        max_def,
    )? {
        Some(updated) => out = updated,
        None => out = insert_field_at_struct_top(&out, &formatted_chart)?,
    }

    // Re-validate final rewritten RON so callers can never receive corrupt text with `Ok`.
    Ruleset::from_ron(&out).map_err(|err| {
        LoadError::Ron(format!(
            "Internal error: rewritten rules.ron failed RON validation ({err})"
        ))
    })?;

    Ok(out)
}

fn pad_right(s: &str, width: usize) -> String {
    let mut out = s.to_string();
    while out.len() < width {
        out.push(' ');
    }
    out
}

/// Format a string as a RON double-quoted string literal (matching JSON
/// escaping for printable Unicode and using valid RON `\u{...}` for controls).
fn ron_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ── Shared byte-level RON scanner (strings, raw strings, comments) ──────────

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// If `bytes[i..]` starts a RON raw string (`r"..."`, `r#"..."#`, ...) not
/// preceded by an identifier character, return the exclusive end index just
/// after the closing quote + matching `#` run.
fn scan_raw_string_end(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'r') {
        return None;
    }
    if i > 0 && is_ident_byte(bytes[i - 1]) {
        return None;
    }
    let mut j = i + 1;
    let mut hashes = 0usize;
    while bytes.get(j) == Some(&b'#') {
        hashes += 1;
        j += 1;
    }
    if bytes.get(j) != Some(&b'"') {
        return None;
    }
    j += 1; // past opening quote
    while j < bytes.len() {
        if bytes[j] == b'"' {
            let mut matched = 0usize;
            while matched < hashes && bytes.get(j + 1 + matched) == Some(&b'#') {
                matched += 1;
            }
            if matched == hashes {
                return Some(j + 1 + hashes);
            }
        }
        j += 1;
    }
    Some(bytes.len())
}

/// If `bytes[i..]` starts an ordinary double-quoted string `"..."`, return the
/// exclusive end index just after the closing quote (respecting `\` escapes).
fn scan_string_end(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let mut j = i + 1;
    while j < bytes.len() {
        match bytes[j] {
            b'\\' => j = (j + 2).min(bytes.len()),
            b'"' => return Some(j + 1),
            _ => j += 1,
        }
    }
    Some(bytes.len())
}

/// If `bytes[i..]` starts a `//` line comment or nested `/* ... */` block
/// comment, return the exclusive end index of the comment (stopping before
/// `\n` for line comments so the newline stays intact).
fn scan_comment_end(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) == Some(&b'/') && bytes.get(i + 1) == Some(&b'/') {
        let mut j = i + 2;
        while j < bytes.len() && bytes[j] != b'\n' {
            j += 1;
        }
        return Some(j);
    }
    if bytes.get(i) == Some(&b'/') && bytes.get(i + 1) == Some(&b'*') {
        let mut j = i + 2;
        let mut depth = 1usize;
        while j < bytes.len() && depth > 0 {
            if bytes[j] == b'/' && bytes.get(j + 1) == Some(&b'*') {
                depth += 1;
                j += 2;
            } else if bytes[j] == b'*' && bytes.get(j + 1) == Some(&b'/') {
                depth -= 1;
                j += 2;
            } else {
                j += 1;
            }
        }
        return Some(j);
    }
    None
}

/// Strip `//` line comments and nested `/* ... */` block comments while keeping
/// exact byte length (`out.len() == src.len()`) and preserving string literals
/// (including raw strings `r#"..."#`) and UTF-8 bytes verbatim.
fn strip_ron_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;

    while i < bytes.len() {
        if let Some(end) = scan_raw_string_end(bytes, i) {
            i = end;
            continue;
        }
        if let Some(end) = scan_string_end(bytes, i) {
            i = end;
            continue;
        }
        if let Some(end) = scan_comment_end(bytes, i) {
            for b in &mut out[i..end] {
                if *b != b'\n' {
                    *b = b' ';
                }
            }
            i = end;
            continue;
        }
        i += 1;
    }

    String::from_utf8(out).unwrap_or_else(|_| src.to_string())
}

/// Return the index of the matching closing delimiter for `clean[open_idx]`,
/// skipping ordinary and raw string literals via the shared scanner.
fn find_balanced_end(clean: &str, open_idx: usize) -> Option<usize> {
    let bytes = clean.as_bytes();
    let open = *bytes.get(open_idx)?;
    let close = match open {
        b'[' => b']',
        b'(' => b')',
        b'{' => b'}',
        _ => return None,
    };
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < bytes.len() {
        if let Some(end) = scan_raw_string_end(bytes, i) {
            i = end;
            continue;
        }
        if let Some(end) = scan_string_end(bytes, i) {
            i = end;
            continue;
        }
        let b = bytes[i];
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

#[derive(Clone, Copy)]
struct TopFieldSpan {
    val_start: usize,
    val_end: usize,
}

struct TopStructSpans {
    open_paren: usize,
    fields: BTreeMap<String, TopFieldSpan>,
}

fn locate_top_level_struct_spans(clean: &str) -> Option<TopStructSpans> {
    let bytes = clean.as_bytes();
    let mut i = 0;
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) == Some(&b'#') && bytes.get(i + 1) == Some(&b'!') {
            i += 2;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if bytes.get(i) == Some(&b'[') {
                i = find_balanced_end(clean, i)? + 1;
                continue;
            }
        }
        break;
    }
    if clean[i..].starts_with("Ruleset") {
        let after_kw = i + "Ruleset".len();
        if bytes.get(after_kw).is_none_or(|&b| !is_ident_byte(b)) {
            i = after_kw;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
        }
    }
    if bytes.get(i) != Some(&b'(') {
        return None;
    }
    let open_paren = i;
    let close_paren = find_balanced_end(clean, open_paren)?;

    let mut fields = BTreeMap::new();
    let mut depth = 0usize;
    let mut entry_start = open_paren + 1;

    let mut record_entry = |start: usize, end: usize| {
        let mut ks = start;
        while ks < end && bytes[ks].is_ascii_whitespace() {
            ks += 1;
        }
        if ks >= end {
            return;
        }
        let slice = &clean[ks..end];
        if let Some((key, val_offset)) = parse_field_key_colon(slice) {
            let vs = ks + val_offset;
            let mut ve = end;
            while ve > vs && bytes[ve - 1].is_ascii_whitespace() {
                ve -= 1;
            }
            fields.insert(
                key.to_string(),
                TopFieldSpan {
                    val_start: vs,
                    val_end: ve,
                },
            );
        }
    };

    let mut j = open_paren + 1;
    while j < close_paren {
        if let Some(end) = scan_raw_string_end(bytes, j) {
            j = end.min(close_paren);
            continue;
        }
        if let Some(end) = scan_string_end(bytes, j) {
            j = end.min(close_paren);
            continue;
        }
        let b = bytes[j];
        if matches!(b, b'(' | b'[' | b'{') {
            depth += 1;
        } else if matches!(b, b')' | b']' | b'}') {
            depth = depth.saturating_sub(1);
        } else if b == b',' && depth == 0 {
            record_entry(entry_start, j);
            entry_start = j + 1;
        }
        j += 1;
    }
    record_entry(entry_start, close_paren);
    Some(TopStructSpans { open_paren, fields })
}

fn parse_field_key_colon(slice: &str) -> Option<(&str, usize)> {
    let bytes = slice.as_bytes();
    let first = *bytes.first()?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut i = 1;
    while i < bytes.len() && is_ident_byte(bytes[i]) {
        i += 1;
    }
    let key = &slice[..i];
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) != Some(&b':') {
        return None;
    }
    i += 1;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    Some((key, i))
}

#[derive(Clone, Copy)]
struct ArrayElemSpan {
    token_start: usize,
    token_end: usize,
    comma_idx: Option<usize>,
}

struct SpanEdit {
    start: usize,
    end: usize,
    text: String,
    order: u8,
}

fn has_ron_comment(src: &str, clean: &str, start: usize, end: usize) -> bool {
    src.as_bytes().get(start..end) != clean.as_bytes().get(start..end)
}

fn locate_array_elem_spans(
    clean: &str,
    open_bracket: usize,
    close_bracket: usize,
) -> Vec<ArrayElemSpan> {
    let bytes = clean.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut seg_start = open_bracket + 1;

    let mut record = |start: usize, end: usize, comma_idx: Option<usize>| {
        let mut ts = start;
        while ts < end && bytes[ts].is_ascii_whitespace() {
            ts += 1;
        }
        let mut te = end;
        while te > ts && bytes[te - 1].is_ascii_whitespace() {
            te -= 1;
        }
        if ts < te {
            out.push(ArrayElemSpan {
                token_start: ts,
                token_end: te,
                comma_idx,
            });
        }
    };

    let mut i = open_bracket + 1;
    while i < close_bracket {
        if let Some(end) = scan_raw_string_end(bytes, i) {
            i = end.min(close_bracket);
            continue;
        }
        if let Some(end) = scan_string_end(bytes, i) {
            i = end.min(close_bracket);
            continue;
        }
        let b = bytes[i];
        if matches!(b, b'(' | b'[' | b'{') {
            depth += 1;
        } else if matches!(b, b')' | b']' | b'}') {
            depth = depth.saturating_sub(1);
        } else if b == b',' && depth == 0 {
            record(seg_start, i, Some(i));
            seg_start = i + 1;
        }
        i += 1;
    }
    record(seg_start, close_bracket, None);
    out
}

fn parse_ron_string_literal(raw: &str) -> Option<String> {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix('r') {
        let hashes = rest.bytes().take_while(|&b| b == b'#').count();
        let body = &rest[hashes..];
        let close = format!("\"{}", "#".repeat(hashes));
        if body.starts_with('"') && body.ends_with(&close) && body.len() > close.len() {
            return Some(body[1..body.len() - close.len()].to_string());
        }
    }
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        return unescape_ron_string(&t[1..t.len() - 1]);
    }
    None
}

fn unescape_ron_string(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let esc = chars.next()?;
        match esc {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            'x' => {
                let h1 = chars.next()?;
                let h2 = chars.next()?;
                let hex: String = [h1, h2].into_iter().collect();
                let val = u8::from_str_radix(&hex, 16).ok()?;
                if val > 0x7f {
                    return None;
                }
                out.push(val as char);
            }
            'u' => {
                if chars.next()? != '{' {
                    return None;
                }
                let mut hex = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == '}' {
                        closed = true;
                        break;
                    }
                    if c != '_' {
                        hex.push(c);
                    }
                }
                if !closed || hex.is_empty() || hex.len() > 6 {
                    return None;
                }
                let cp = u32::from_str_radix(&hex, 16).ok()?;
                out.push(char::from_u32(cp)?);
            }
            '\n' | '\r' => {
                while matches!(chars.peek(), Some(' ' | '\t' | '\r' | '\n')) {
                    chars.next();
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

fn parse_ron_rational(raw: &str) -> Option<Rational> {
    let t = raw.trim();
    if !t.starts_with('[') || find_balanced_end(t, 0)? != t.len() - 1 {
        return None;
    }
    let elems = locate_array_elem_spans(t, 0, t.len() - 1);
    if elems.len() != 2 {
        return None;
    }
    let num_s = t[elems[0].token_start..elems[0].token_end].replace('_', "");
    let den_s = t[elems[1].token_start..elems[1].token_end].replace('_', "");
    let num = num_s.parse::<u32>().ok()?;
    let den = den_s.parse::<u32>().ok()?;
    Some(Rational { num, den })
}

struct ParsedChartEntry {
    atk: String,
    def: String,
    mult: Rational,
    mult_start: usize,
    mult_end: usize,
}

fn locate_chart_entry_mult_span(clean: &str, sp: ArrayElemSpan) -> Option<ParsedChartEntry> {
    let slice = &clean[sp.token_start..sp.token_end];
    let rel_paren = slice.find('(')?;
    if !slice.ends_with(')') {
        return None;
    }
    let paren_open = sp.token_start + rel_paren;
    let paren_close = sp.token_end - 1;
    let fields = locate_array_elem_spans(clean, paren_open, paren_close);
    let mut atk = None;
    let mut def = None;
    let mut mult = None;
    let mut mult_start = 0usize;
    let mut mult_end = 0usize;
    for fs in fields {
        let piece = &clean[fs.token_start..fs.token_end];
        let (key, val_off) = parse_field_key_colon(piece)?;
        let vs = fs.token_start + val_off;
        let ve = fs.token_end;
        let val_raw = &clean[vs..ve];
        match key {
            "atk" => atk = Some(parse_ron_string_literal(val_raw)?),
            "def" => def = Some(parse_ron_string_literal(val_raw)?),
            "mult" => {
                mult = Some(parse_ron_rational(val_raw)?);
                mult_start = vs;
                mult_end = ve;
            }
            _ => return None,
        }
    }
    Some(ParsedChartEntry {
        atk: atk?,
        def: def?,
        mult: mult?,
        mult_start,
        mult_end,
    })
}

/// Compute a strictly forward-only, non-overlapping removal range for `elem`.
///
/// Unlike backtracking to `prev.comma_idx`, forward-only ranges guarantee that
/// deleting any subset of adjacent inline elements never produces overlapping
/// byte intervals (and RON permits trailing commas on surviving elements).
fn compute_elem_removal_range(
    src: &str,
    clean: &str,
    open_bracket: usize,
    close_bracket: usize,
    elem: ArrayElemSpan,
) -> (usize, usize, bool) {
    let sb = src.as_bytes();
    let raw_end = elem.comma_idx.map(|c| c + 1).unwrap_or(elem.token_end);
    let has_internal = has_ron_comment(src, clean, elem.token_start, raw_end);

    let mut line_end = raw_end;
    while line_end < close_bracket && sb[line_end] != b'\n' {
        line_end += 1;
    }
    let no_other_on_line = clean[raw_end..line_end].trim().is_empty();
    let has_trailing = no_other_on_line && has_ron_comment(src, clean, raw_end, line_end);
    let has_comment = has_internal || has_trailing;

    let mut ls = elem.token_start;
    while ls > open_bracket + 1 && matches!(sb[ls - 1], b' ' | b'\t') {
        ls -= 1;
    }
    let starts_own_line = ls > open_bracket && sb[ls - 1] == b'\n';
    if starts_own_line {
        let mut re = raw_end;
        while re < close_bracket && matches!(sb[re], b' ' | b'\t') {
            re += 1;
        }
        if re < close_bracket && sb[re] == b'\n' {
            return (ls, re + 1, has_comment);
        }
        if re + 1 < close_bracket && sb[re] == b'\r' && sb[re + 1] == b'\n' {
            return (ls, re + 2, has_comment);
        }
        return (ls, raw_end, has_comment);
    }

    if elem.comma_idx.is_some() {
        let mut re = raw_end;
        while re < close_bracket && matches!(sb[re], b' ' | b'\t') {
            re += 1;
        }
        return (elem.token_start, re.min(close_bracket), has_comment);
    }

    (elem.token_start, raw_end.min(close_bracket), has_comment)
}

fn append_items_to_commented_array(
    src: &str,
    open_bracket: usize,
    close_bracket: usize,
    surviving: &[ArrayElemSpan],
    formatted_items: &[String],
    edits: &mut Vec<SpanEdit>,
) {
    if formatted_items.is_empty() {
        return;
    }
    let is_multiline = src[open_bracket..=close_bracket].contains('\n');
    if let Some(last) = surviving.last() {
        if last.comma_idx.is_none() {
            edits.push(SpanEdit {
                start: last.token_end,
                end: last.token_end,
                text: ",".to_string(),
                order: 0,
            });
        }
    }
    let sb = src.as_bytes();
    if is_multiline {
        let mut close_line_start = close_bracket;
        while close_line_start > open_bracket + 1
            && matches!(sb[close_line_start - 1], b' ' | b'\t')
        {
            close_line_start -= 1;
        }
        let close_indent = &src[close_line_start..close_bracket];
        let mut elem_indent = format!("{close_indent}    ");
        for sp in surviving {
            let mut ls = sp.token_start;
            while ls > open_bracket + 1 && matches!(sb[ls - 1], b' ' | b'\t') {
                ls -= 1;
            }
            if ls > open_bracket && sb[ls - 1] == b'\n' {
                elem_indent = src[ls..sp.token_start].to_string();
                break;
            }
        }
        let block = formatted_items
            .iter()
            .map(|it| format!("{elem_indent}{it},"))
            .collect::<Vec<_>>()
            .join("\n");
        if close_line_start > open_bracket && sb[close_line_start - 1] == b'\n' {
            edits.push(SpanEdit {
                start: close_line_start,
                end: close_line_start,
                text: format!("{block}\n"),
                order: 1,
            });
        } else {
            edits.push(SpanEdit {
                start: close_bracket,
                end: close_bracket,
                text: format!("\n{block}\n{close_indent}"),
                order: 1,
            });
        }
        return;
    }

    let joined = formatted_items.join(", ");
    let needs_space = close_bracket > open_bracket + 1
        && !matches!(sb[close_bracket - 1], b' ' | b'\t' | b'\n' | b'\r' | b'[');
    edits.push(SpanEdit {
        start: close_bracket,
        end: close_bracket,
        text: if needs_space {
            format!(" {joined}")
        } else {
            joined
        },
        order: 1,
    });
}

/// Apply `edits` safely in reverse byte order, merging pure-deletion spans
/// that touch/overlap and rejecting invalid bounds, non-char boundaries, or
/// overlapping non-deletion edits instead of panicking.
fn apply_span_edits(src: &str, mut edits: Vec<SpanEdit>) -> Result<String, LoadError> {
    if edits.is_empty() {
        return Ok(src.to_string());
    }
    for ed in &edits {
        if ed.start > ed.end
            || ed.end > src.len()
            || !src.is_char_boundary(ed.start)
            || !src.is_char_boundary(ed.end)
        {
            return Err(LoadError::Ron(
                "Internal error: invalid edit span while rewriting rules.ron".to_string(),
            ));
        }
    }

    // Merge overlapping/adjacent pure deletions so batched removals stay disjoint.
    let mut deletions: Vec<SpanEdit> = Vec::new();
    let mut others: Vec<SpanEdit> = Vec::new();
    for ed in edits.drain(..) {
        if ed.text.is_empty() && ed.start < ed.end {
            deletions.push(ed);
        } else {
            others.push(ed);
        }
    }
    deletions.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
    let mut merged_deletions: Vec<SpanEdit> = Vec::with_capacity(deletions.len());
    for del in deletions {
        if let Some(last) = merged_deletions.last_mut() {
            if del.start <= last.end {
                last.end = last.end.max(del.end);
                continue;
            }
        }
        merged_deletions.push(del);
    }

    let mut all = others;
    all.extend(merged_deletions);
    all.sort_by(|a, b| b.start.cmp(&a.start).then(b.order.cmp(&a.order)));

    let mut prev_start = src.len();
    let mut out = src.to_string();
    for ed in all {
        if ed.end > prev_start {
            return Err(LoadError::Ron(
                "Internal error: overlapping edit spans while rewriting rules.ron".to_string(),
            ));
        }
        out.replace_range(ed.start..ed.end, &ed.text);
        prev_start = ed.start;
    }
    Ok(out)
}

fn insert_field_at_struct_top(src: &str, formatted_field: &str) -> Result<String, LoadError> {
    let clean = strip_ron_comments(src);
    let spans = locate_top_level_struct_spans(&clean).ok_or_else(|| {
        LoadError::Ron(
            "Cannot update type_chart: rules.ron must start with a top-level `Ruleset(...)` or `(...)` struct."
                .to_string(),
        )
    })?;
    let after = &src[spans.open_paren + 1..];
    let first_non_ws = after.bytes().position(|b| !b.is_ascii_whitespace());
    let has_leading_newline = match first_non_ws {
        Some(pos) => after[..pos].contains('\n'),
        None => after.contains('\n'),
    };
    let trimmed_after = if has_leading_newline {
        after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix('\n'))
            .unwrap_or(after)
    } else {
        after
    };
    let trailing_sep = if has_leading_newline { "\n" } else { "\n    " };
    Ok(format!(
        "{}\n    {formatted_field},{trailing_sep}{trimmed_after}",
        &src[..=spans.open_paren],
    ))
}

fn patch_types_in_ron(src: &str, types: &[String]) -> Result<Option<String>, LoadError> {
    let clean = strip_ron_comments(src);
    let Some(spans) = locate_top_level_struct_spans(&clean) else {
        return Ok(None);
    };
    let Some(hit) = spans.fields.get("types").copied() else {
        return Ok(None);
    };
    let open_bracket = hit.val_start;
    let close_bracket = hit.val_end.saturating_sub(1);
    let formatted_array = format!(
        "[{}]",
        types
            .iter()
            .map(|t| ron_quote(t))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if clean.as_bytes().get(open_bracket) != Some(&b'[')
        || clean.as_bytes().get(close_bracket) != Some(&b']')
    {
        return Ok(Some(format!(
            "{}{formatted_array}{}",
            &src[..hit.val_start],
            &src[hit.val_end..]
        )));
    }

    let elem_spans = locate_array_elem_spans(&clean, open_bracket, close_bracket);
    let existing: Vec<String> = elem_spans
        .iter()
        .map(|sp| {
            parse_ron_string_literal(&clean[sp.token_start..sp.token_end]).unwrap_or_default()
        })
        .collect();
    if existing.len() == types.len() && existing.iter().zip(types).all(|(a, b)| a == b) {
        return Ok(Some(src.to_string()));
    }
    if !has_ron_comment(src, &clean, open_bracket, close_bracket + 1) {
        return Ok(Some(format!(
            "{}{formatted_array}{}",
            &src[..hit.val_start],
            &src[hit.val_end..]
        )));
    }

    if elem_spans.len() == types.len() {
        let mut edits = Vec::new();
        for (i, sp) in elem_spans.iter().enumerate() {
            if existing[i] == types[i] {
                continue;
            }
            if has_ron_comment(src, &clean, sp.token_start, sp.token_end) {
                return Err(LoadError::Ron(
                    "Refusing to overwrite comment inside types: [...] — edit types in the Raw RON editor."
                        .to_string(),
                ));
            }
            edits.push(SpanEdit {
                start: sp.token_start,
                end: sp.token_end,
                text: ron_quote(&types[i]),
                order: 0,
            });
        }
        return Ok(Some(apply_span_edits(src, edits)?));
    }

    let mut surviving_indices = Vec::new();
    let mut deleted_indices = Vec::new();
    for (i, name) in existing.iter().enumerate() {
        if types.iter().any(|t| t == name) {
            surviving_indices.push(i);
        } else {
            deleted_indices.push(i);
        }
    }
    let mut cursor = 0usize;
    let mut matched_desired = Vec::new();
    for &surv_idx in &surviving_indices {
        let target = &existing[surv_idx];
        let Some(pos) = types[cursor..].iter().position(|t| t == target) else {
            return Err(LoadError::Ron(
                "Refusing to reorder commented entries in types: [...] — edit types in the Raw RON editor so comments stay aligned."
                    .to_string(),
            ));
        };
        let found = cursor + pos;
        matched_desired.push(found);
        cursor = found + 1;
    }

    let mut edits = Vec::new();
    for del_idx in deleted_indices {
        let (start, end, has_comment) = compute_elem_removal_range(
            src,
            &clean,
            open_bracket,
            close_bracket,
            elem_spans[del_idx],
        );
        if has_comment {
            return Err(LoadError::Ron(
                "Refusing to remove commented entry from types: [...] — update or remove its comment in the Raw RON editor first."
                    .to_string(),
            ));
        }
        edits.push(SpanEdit {
            start,
            end,
            text: String::new(),
            order: 0,
        });
    }

    let mut prev_desired: isize = -1;
    for (k, &surv_idx) in surviving_indices.iter().enumerate() {
        let desired_idx = matched_desired[k];
        if desired_idx as isize > prev_desired + 1 {
            let start = (prev_desired + 1) as usize;
            let mid = types[start..desired_idx]
                .iter()
                .map(|t| format!("{}, ", ron_quote(t)))
                .collect::<String>();
            let anchor = elem_spans[surv_idx].token_start;
            edits.push(SpanEdit {
                start: anchor,
                end: anchor,
                text: mid,
                order: 0,
            });
        }
        prev_desired = desired_idx as isize;
    }
    let tail_start = (prev_desired + 1) as usize;
    let trailing: Vec<String> = types[tail_start..].iter().map(|t| ron_quote(t)).collect();
    let surviving_spans: Vec<ArrayElemSpan> =
        surviving_indices.iter().map(|&i| elem_spans[i]).collect();
    append_items_to_commented_array(
        src,
        open_bracket,
        close_bracket,
        &surviving_spans,
        &trailing,
        &mut edits,
    );
    Ok(Some(apply_span_edits(src, edits)?))
}

fn patch_type_chart_in_ron(
    src: &str,
    types: &[String],
    non_neutral: &[&TypeChartEntry],
    formatted_chart: &str,
    max_atk: usize,
    max_def: usize,
) -> Result<Option<String>, LoadError> {
    let clean = strip_ron_comments(src);
    let Some(spans) = locate_top_level_struct_spans(&clean) else {
        return Ok(None);
    };
    let Some(hit) = spans.fields.get("type_chart").copied() else {
        return Ok(None);
    };
    let open_bracket = hit.val_start;
    let close_bracket = hit.val_end.saturating_sub(1);
    let formatted_array = formatted_chart
        .strip_prefix("type_chart:")
        .map(str::trim_start)
        .unwrap_or(formatted_chart);
    if clean.as_bytes().get(open_bracket) != Some(&b'[')
        || clean.as_bytes().get(close_bracket) != Some(&b']')
        || !has_ron_comment(src, &clean, open_bracket, close_bracket + 1)
    {
        return Ok(Some(format!(
            "{}{formatted_array}{}",
            &src[..hit.val_start],
            &src[hit.val_end..]
        )));
    }

    let elem_spans = locate_array_elem_spans(&clean, open_bracket, close_bracket);
    let pair_key = |atk: &str, def: &str| format!("{}=>{}", ron_quote(atk), ron_quote(def));
    let mut desired_map: BTreeMap<String, &TypeChartEntry> = BTreeMap::new();
    let mut desired_order: Vec<String> = Vec::new();
    for &e in non_neutral {
        let key = pair_key(&e.atk, &e.def);
        if desired_map.insert(key.clone(), e).is_none() {
            desired_order.push(key);
        }
    }
    let mut matched = BTreeMap::new();
    let mut surviving = Vec::new();
    let mut edits = Vec::new();

    for &sp in &elem_spans {
        let parsed = locate_chart_entry_mult_span(&clean, sp).ok_or_else(|| {
            LoadError::Ron(
                "Refusing to rewrite type_chart: existing rules.ron has an unparseable type_chart entry. Fix the RON syntax first."
                    .to_string(),
            )
        })?;
        let key = pair_key(&parsed.atk, &parsed.def);
        if !matched.contains_key(&key) {
            if let Some(&desired) = desired_map.get(&key) {
                matched.insert(key, ());
                surviving.push(sp);
                if desired.mult.num != parsed.mult.num || desired.mult.den != parsed.mult.den {
                    if has_ron_comment(src, &clean, parsed.mult_start, parsed.mult_end) {
                        return Err(LoadError::Ron(
                            "Refusing to overwrite comment inside mult: [...] — edit this matchup in the Raw RON editor."
                                .to_string(),
                        ));
                    }
                    edits.push(SpanEdit {
                        start: parsed.mult_start,
                        end: parsed.mult_end,
                        text: format!("[{}, {}]", desired.mult.num, desired.mult.den),
                        order: 0,
                    });
                }
                continue;
            }
        }
        let (start, end, has_comment) =
            compute_elem_removal_range(src, &clean, open_bracket, close_bracket, sp);
        if !has_comment {
            edits.push(SpanEdit {
                start,
                end,
                text: String::new(),
                order: 0,
            });
            continue;
        }
        if !matched.contains_key(&key)
            && types.iter().any(|t| t == &parsed.atk)
            && types.iter().any(|t| t == &parsed.def)
        {
            if has_ron_comment(src, &clean, parsed.mult_start, parsed.mult_end) {
                return Err(LoadError::Ron(
                    "Refusing to overwrite comment inside mult: [...] — edit this matchup in the Raw RON editor."
                        .to_string(),
                ));
            }
            matched.insert(key, ());
            surviving.push(sp);
            if parsed.mult.num != 1 || parsed.mult.den != 1 {
                edits.push(SpanEdit {
                    start: parsed.mult_start,
                    end: parsed.mult_end,
                    text: "[1, 1]".to_string(),
                    order: 0,
                });
            }
            continue;
        }
        return Err(LoadError::Ron(
            "Refusing to remove commented entry from type_chart: [...] — update or remove its comment in the Raw RON editor first."
                .to_string(),
        ));
    }

    let mut added = Vec::new();
    for key in desired_order {
        if matched.contains_key(&key) {
            continue;
        }
        let e = desired_map[&key];
        let a = pad_right(&format!("{},", ron_quote(&e.atk)), max_atk + 2);
        let d = pad_right(&format!("{},", ron_quote(&e.def)), max_def + 2);
        added.push(format!(
            "( atk: {a} def: {d} mult: [{}, {}] )",
            e.mult.num, e.mult.den
        ));
    }
    append_items_to_commented_array(
        src,
        open_bracket,
        close_bracket,
        &surviving,
        &added,
        &mut edits,
    );
    Ok(Some(apply_span_edits(src, edits)?))
}

/// Best-effort recovery of top-level `stats`, `types`, `resources`, and
/// `type_chart` entries (plus `unparsed_*` counts matching the editor contract)
/// when whole-struct RON deserialization fails (e.g. an `Effect` schema error).
pub fn extract_ruleset_header_fallback(src: &str) -> Option<RulesetHeaderFallback> {
    let clean = strip_ron_comments(src);
    let spans = locate_top_level_struct_spans(&clean)?;
    let read_list = |field: &str| -> (Vec<String>, usize) {
        let Some(sp) = spans.fields.get(field) else {
            return (Vec::new(), 0);
        };
        if clean.as_bytes().get(sp.val_start) != Some(&b'[')
            || clean.as_bytes().get(sp.val_end.saturating_sub(1)) != Some(&b']')
        {
            return (Vec::new(), 1);
        }
        let mut items = Vec::new();
        let mut unparsed = 0usize;
        for el in locate_array_elem_spans(&clean, sp.val_start, sp.val_end - 1) {
            if let Some(s) = parse_ron_string_literal(&clean[el.token_start..el.token_end]) {
                items.push(s);
            } else {
                unparsed += 1;
            }
        }
        (items, unparsed)
    };
    let (stats, _) = read_list("stats");
    let (types, unparsed_type_entries) = read_list("types");
    let (resources, _) = read_list("resources");
    let mut type_chart = Vec::new();
    let mut unparsed_type_chart_entries = 0usize;
    if let Some(sp) = spans.fields.get("type_chart") {
        if clean.as_bytes().get(sp.val_start) == Some(&b'[')
            && clean.as_bytes().get(sp.val_end.saturating_sub(1)) == Some(&b']')
        {
            for el in locate_array_elem_spans(&clean, sp.val_start, sp.val_end - 1) {
                if let Some(entry) = locate_chart_entry_mult_span(&clean, el) {
                    type_chart.push(TypeChartEntry {
                        atk: entry.atk,
                        def: entry.def,
                        mult: entry.mult,
                    });
                } else {
                    unparsed_type_chart_entries += 1;
                }
            }
        } else {
            unparsed_type_chart_entries = 1;
        }
    }
    Some(RulesetHeaderFallback {
        stats,
        types,
        resources,
        type_chart,
        unparsed_type_entries,
        unparsed_type_chart_entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_types_and_chart_while_preserving_comments_and_effects() {
        let src = r#"// Top comment
Ruleset(
    stats: ["hp", "attack"],
    types: [
        "Fire", // hot
        "Ice",
    ],
    resources: ["mp"],
    type_chart: [
        ( atk: "Fire", def: "Ice", mult: [2, 1] ), // melt
    ],
    effects: [
        Effect(id: "burn", kind: Status, hooks: []),
    ],
)
"#;
        let updated = update_type_chart_in_ron(
            src,
            &["Fire".into(), "Ice".into(), "Wind".into()],
            &[
                TypeChartEntry {
                    atk: "Fire".into(),
                    def: "Ice".into(),
                    mult: Rational { num: 3, den: 1 },
                },
                TypeChartEntry {
                    atk: "Wind".into(),
                    def: "Fire".into(),
                    mult: Rational { num: 2, den: 1 },
                },
            ],
        )
        .unwrap();
        assert!(updated.contains("// Top comment"));
        assert!(updated.contains("// hot"));
        assert!(updated.contains("// melt"));
        assert!(updated.contains("mult: [3, 1]"));
        assert!(updated.contains("\"Wind\""));
        assert!(updated.contains("Effect(id: \"burn\""));
        let parsed = Ruleset::from_ron(&updated).unwrap();
        assert_eq!(parsed.types, vec!["Fire", "Ice", "Wind"]);
        assert_eq!(parsed.type_chart.len(), 2);
    }

    #[test]
    fn refuses_malformed_ron_and_commented_removals() {
        assert!(update_type_chart_in_ron("Ruleset(unclosed", &["Fire".into()], &[]).is_err());
        let src = "Ruleset(types: [\"Fire\", \"Ice\" /* keep */], type_chart: [], effects: [])";
        let err = update_type_chart_in_ron(src, &["Fire".into()], &[]).unwrap_err();
        assert!(err.to_string().contains("commented entry"));
    }

    #[test]
    fn deleting_adjacent_inline_trailing_elements_never_panics_or_corrupts() {
        let spaced = r#"Ruleset(types:[/*n*/"A","B",        "C"])"#;
        let out1 = update_type_chart_in_ron(spaced, &["A".into()], &[]).unwrap();
        let p1 = Ruleset::from_ron(&out1).unwrap();
        assert_eq!(p1.types, vec!["A"]);
        assert!(out1.contains("/*n*/"));

        let multiline = "Ruleset(\ntypes: [ /*note*/ \"A\", \"B\", \"C\" ],\n effects: []\n)";
        let out2 = update_type_chart_in_ron(multiline, &["A".into()], &[]).unwrap();
        let p2 = Ruleset::from_ron(&out2).unwrap();
        assert_eq!(p2.types, vec!["A"]);
        assert!(out2.contains("/*note*/"));

        let multibyte = "Ruleset(types: [/*注释*/\"火\", \"水\", \"木\"])";
        let out3 = update_type_chart_in_ron(multibyte, &["火".into()], &[]).unwrap();
        assert_eq!(Ruleset::from_ron(&out3).unwrap().types, vec!["火"]);
    }

    #[test]
    fn handles_raw_strings_with_embedded_quotes_and_comment_markers() {
        let src = r##"Ruleset(
    types: [r#"a"b"#, r#"c//d"#, "E"],
    type_chart: [(atk: r#"a"b"#, def: "E", mult: [2, 1])],
    effects: [],
)"##;
        let updated = update_type_chart_in_ron(
            src,
            &["a\"b".into(), "c//d".into(), "E".into()],
            &[TypeChartEntry {
                atk: "a\"b".into(),
                def: "E".into(),
                mult: Rational { num: 3, den: 2 },
            }],
        )
        .unwrap();
        let parsed = Ruleset::from_ron(&updated).unwrap();
        assert_eq!(parsed.types, vec!["a\"b", "c//d", "E"]);
        assert_eq!(parsed.type_chart[0].mult, Rational { num: 3, den: 2 });
    }

    #[test]
    fn header_fallback_reports_unparsed_counts_and_insert_formats_cleanly() {
        let broken = r#"Ruleset(
            stats: ["hp"],
            types: ["Fire", 123],
            type_chart: [(atk: "Fire", def: "Ice", mult: [2, 1]), (bad)],
            effects: [Effect(id: "x", kind: BadKind, hooks: [])],
        )"#;
        let fb = extract_ruleset_header_fallback(broken).unwrap();
        assert_eq!(fb.types, vec!["Fire"]);
        assert_eq!(fb.unparsed_type_entries, 1);
        assert_eq!(fb.type_chart.len(), 1);
        assert_eq!(fb.unparsed_type_chart_entries, 1);

        let compact = "Ruleset(types: [\"Fire\"], effects: [])";
        let inserted = update_type_chart_in_ron(compact, &["Fire".into()], &[]).unwrap();
        assert!(
            inserted.contains("type_chart: [],\n    types:"),
            "{inserted}"
        );
        assert!(Ruleset::from_ron(&inserted).is_ok());
    }
}
