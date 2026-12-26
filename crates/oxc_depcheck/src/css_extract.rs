// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

use crate::js_extract::line_of;

/// One extracted local CSS `@import` or `url(...)` reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssImportRef {
    pub specifier: String,
    pub line: usize,
}

/// Returns true if a CSS URL/import specifier should be ignored by dependency checking.
pub fn is_ignored_css_specifier(spec: &str) -> bool {
    let trimmed = spec.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('/') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("data:")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("blob:")
        || lower.starts_with("about:")
}

/// Replaces `/* ... */` CSS block comments with spaces while preserving quotes and line numbers.
pub fn strip_css_comments(css: &str) -> String {
    let bytes = css.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let quote = b;
            out.push(b);
            i += 1;
            while i < bytes.len() {
                let c = bytes[i];
                out.push(c);
                i += 1;
                if c == b'\\' && i < bytes.len() {
                    out.push(bytes[i]);
                    i += 1;
                } else if c == quote {
                    break;
                }
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            out.push(b' ');
            out.push(b' ');
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    out.push(b' ');
                    out.push(b' ');
                    i += 2;
                    break;
                }
                out.push(if bytes[i] == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
            continue;
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| css.to_string())
}

/// Extracts all non-ignored `@import` and `url(...)` references from comment-stripped CSS.
pub fn extract_css_refs(css: &str) -> Vec<CssImportRef> {
    let stripped = strip_css_comments(css);
    let bytes = stripped.as_bytes();
    let mut refs = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            i = skip_quoted(bytes, i);
            continue;
        }
        if b == b'@'
            && !is_ident_before(bytes, i)
            && starts_with_ignore_ascii_case(&stripped[i..], "@import")
        {
            let after_kw = i + "@import".len();
            if after_kw < bytes.len()
                && (bytes[after_kw].is_ascii_whitespace()
                    || bytes[after_kw] == b'"'
                    || bytes[after_kw] == b'\'')
            {
                if let Some((spec, next_i)) = parse_at_import_target(&stripped, after_kw) {
                    if !is_ignored_css_specifier(&spec) {
                        refs.push(CssImportRef {
                            specifier: spec.trim().to_string(),
                            line: line_of(&stripped, i),
                        });
                    }
                    i = next_i;
                    continue;
                }
            }
        }
        if (b == b'u' || b == b'U')
            && !is_ident_before(bytes, i)
            && starts_with_ignore_ascii_case(&stripped[i..], "url(")
        {
            if let Some((spec, next_i)) = parse_url_call(&stripped, i) {
                if !is_ignored_css_specifier(&spec) {
                    refs.push(CssImportRef {
                        specifier: spec.trim().to_string(),
                        line: line_of(&stripped, i),
                    });
                }
                i = next_i;
                continue;
            }
        }
        i += 1;
    }
    refs
}

fn is_ident_before(bytes: &[u8], pos: usize) -> bool {
    pos > 0 && is_css_ident_byte(bytes[pos - 1])
}

fn is_css_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn skip_quoted(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn parse_quoted_string(css: &str, start: usize) -> Option<(String, usize)> {
    let bytes = css.as_bytes();
    let quote = bytes[start];
    let end = skip_quoted(bytes, start);
    if end <= start + 1 || bytes[end - 1] != quote {
        return None;
    }
    Some((unescape_css_string(&css[start + 1..end - 1]), end))
}

fn unescape_css_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_at_import_target(css: &str, mut i: usize) -> Option<(String, usize)> {
    let bytes = css.as_bytes();
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    if bytes[i] == b'"' || bytes[i] == b'\'' {
        return parse_quoted_string(css, i);
    }
    if starts_with_ignore_ascii_case(&css[i..], "url(") {
        return parse_url_call(css, i);
    }
    None
}

fn parse_url_call(css: &str, start: usize) -> Option<(String, usize)> {
    let bytes = css.as_bytes();
    let mut j = start + "url(".len();
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j >= bytes.len() {
        return None;
    }
    let (spec, mut k) = if bytes[j] == b'"' || bytes[j] == b'\'' {
        parse_quoted_string(css, j)?
    } else {
        let mut k = j;
        while k < bytes.len() && bytes[k] != b')' && !bytes[k].is_ascii_whitespace() {
            if bytes[k] == b'\\' && k + 1 < bytes.len() {
                k += 2;
            } else {
                k += 1;
            }
        }
        (unescape_css_string(&css[j..k]), k)
    };
    while k < bytes.len() && bytes[k].is_ascii_whitespace() {
        k += 1;
    }
    if k >= bytes.len() || bytes[k] != b')' {
        return None;
    }
    Some((spec, k + 1))
}
