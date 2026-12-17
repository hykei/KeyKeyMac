//! Pure-Rust Apple XML Property List (`.plist` v1.0) parser and atomic writer.
//!
//! Replaces 13,353 lines of 2007 Expat `2.0.1` (`PVPropertyListExpat.cpp`).
//! Supports `<dict>`, `<array>`, `<string>`, `<true/>`, `<false/>`, `<integer>`,
//! XML comments, `<!DOCTYPE ...>`, CDATA, and XML entity decoding.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::platform;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlistValue {
    String(String),
    Array(Vec<PlistValue>),
    Dict(BTreeMap<String, PlistValue>),
}

impl PlistValue {
    pub fn empty_dict() -> Self {
        Self::Dict(BTreeMap::new())
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[PlistValue]> {
        match self {
            Self::Array(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&BTreeMap<String, PlistValue>> {
        match self {
            Self::Dict(m) => Some(m),
            _ => None,
        }
    }

    pub fn as_dict_mut(&mut self) -> Option<&mut BTreeMap<String, PlistValue>> {
        match self {
            Self::Dict(m) => Some(m),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&PlistValue> {
        self.as_dict()?.get(key)
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_str()
    }

    pub fn get_bool(&self, key: &str, default_val: bool) -> bool {
        match self.get_str(key) {
            Some(s) => s.eq_ignore_ascii_case("true") || s == "1",
            None => default_val,
        }
    }

    pub fn get_i32(&self, key: &str, default_val: i32) -> i32 {
        match self.get_str(key) {
            Some(s) => s.trim().parse::<i32>().unwrap_or(default_val),
            None => default_val,
        }
    }

    pub fn get_string_array(&self, key: &str) -> Vec<String> {
        let Some(arr) = self.get(key).and_then(|v| v.as_array()) else {
            return Vec::new();
        };
        arr.iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect()
    }

    pub fn set_string(&mut self, key: impl Into<String>, val: impl Into<String>) {
        if let Some(d) = self.as_dict_mut() {
            d.insert(key.into(), Self::String(val.into()));
        }
    }

    pub fn set_bool(&mut self, key: impl Into<String>, val: bool) {
        self.set_string(key, if val { "true" } else { "false" });
    }

    pub fn set_string_array(&mut self, key: impl Into<String>, vals: Vec<String>) {
        if let Some(d) = self.as_dict_mut() {
            d.insert(
                key.into(),
                Self::Array(vals.into_iter().map(Self::String).collect()),
            );
        }
    }
}

pub fn parse_plist_str(input: &str) -> Result<PlistValue, String> {
    let mut parser = XmlPlistParser::new(input);
    parser.parse_document()
}

pub fn load_plist_file(path: &Path) -> Result<PlistValue, String> {
    let data = fs::read_to_string(path).map_err(|e| format!("read plist failed: {e}"))?;
    parse_plist_str(&data)
}

pub fn serialize_plist(root: &PlistValue) -> String {
    let mut out = String::with_capacity(512);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<plist version=\"1.0\">\n");
    write_value_xml(&mut out, root, 0);
    out.push_str("</plist>\n");
    out
}

fn write_xml_escaped(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
}

fn write_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write_value_xml(out: &mut String, val: &PlistValue, depth: usize) {
    match val {
        PlistValue::String(s) => {
            write_indent(out, depth);
            out.push_str("<string>");
            write_xml_escaped(out, s);
            out.push_str("</string>\n");
        }
        PlistValue::Array(items) => {
            write_indent(out, depth);
            if items.is_empty() {
                out.push_str("<array/>\n");
                return;
            }
            out.push_str("<array>\n");
            for item in items {
                write_value_xml(out, item, depth + 1);
            }
            write_indent(out, depth);
            out.push_str("</array>\n");
        }
        PlistValue::Dict(map) => {
            write_indent(out, depth);
            if map.is_empty() {
                out.push_str("<dict/>\n");
                return;
            }
            out.push_str("<dict>\n");
            for (k, v) in map {
                write_indent(out, depth + 1);
                out.push_str("<key>");
                write_xml_escaped(out, k);
                out.push_str("</key>\n");
                write_value_xml(out, v, depth + 1);
            }
            write_indent(out, depth);
            out.push_str("</dict>\n");
        }
    }
}

/// Atomically writes `root` to `path` via temp file + `MoveFileExW` with retry on sharing lock.
pub fn write_plist_atomic(path: &Path, root: &PlistValue) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("create plist dir failed: {e}"))?;
        }
    }

    let xml = serialize_plist(root);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut tmp_name = path.as_os_str().to_os_string();
    tmp_name.push(format!(".{pid}.{seq}.tmp"));
    let tmp_path = PathBuf::from(tmp_name);

    {
        let mut f = fs::File::create(&tmp_path)
            .map_err(|e| format!("create temp plist failed: {e}"))?;
        f.write_all(xml.as_bytes())
            .map_err(|e| format!("write temp plist failed: {e}"))?;
        let _ = f.sync_all();
    }

    // 8 retries * 15ms = 120ms budget: beats transient 30ms sharing locks while failing promptly
    // when a reader holds a persistent exclusive lock (>100ms).
    match platform::move_file_replace_with_retry(&tmp_path, path, 8, 15) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(format!("atomic replace failed (OS error {err})"))
        }
    }
}

/// Stateful `.plist` store with dirty-flag preservation on transient/persistent write failure.
pub struct PlistFile {
    path: PathBuf,
    root: PlistValue,
    dirty: bool,
    last_stamp: Option<(u64, u64)>,
}

impl PlistFile {
    pub fn open_or_new(path: PathBuf, read_if_exists: bool) -> Self {
        let mut root = PlistValue::empty_dict();
        let mut last_stamp = None;
        if read_if_exists && path.exists() {
            if let Ok(parsed) = load_plist_file(&path) {
                if matches!(parsed, PlistValue::Dict(_)) {
                    root = parsed;
                    last_stamp = platform::file_write_stamp(&path);
                }
            }
        }
        Self {
            path,
            root,
            dirty: false,
            last_stamp,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn root(&self) -> &PlistValue {
        &self.root
    }

    pub fn root_mut(&mut self) -> &mut PlistValue {
        self.dirty = true;
        &mut self.root
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn reload_if_changed(&mut self, force: bool) -> bool {
        let cur_stamp = platform::file_write_stamp(&self.path);
        if !force && cur_stamp == self.last_stamp {
            return false;
        }
        if let Ok(parsed) = load_plist_file(&self.path) {
            if matches!(parsed, PlistValue::Dict(_)) {
                self.root = parsed;
                self.last_stamp = cur_stamp;
                self.dirty = false;
                return true;
            }
        }
        false
    }

    pub fn write(&mut self) -> bool {
        if !self.dirty && self.path.exists() {
            return true;
        }
        match write_plist_atomic(&self.path, &self.root) {
            Ok(()) => {
                self.dirty = false;
                self.last_stamp = platform::file_write_stamp(&self.path);
                true
            }
            Err(_) => {
                self.dirty = true;
                false
            }
        }
    }
}

struct XmlPlistParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> XmlPlistParser<'a> {
    fn new(src: &'a str) -> Self {
        let start = if src.starts_with('\u{FEFF}') { 3 } else { 0 };
        Self { src, pos: start }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_ws_and_misc(&mut self) {
        loop {
            let before = self.pos;
            while let Some(ch) = self.rest().chars().next() {
                if ch.is_whitespace() {
                    self.pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if self.rest().starts_with("<?") {
                if let Some(end) = self.rest().find("?>") {
                    self.pos += end + 2;
                } else {
                    self.pos = self.src.len();
                    break;
                }
            } else if self.rest().starts_with("<!--") {
                if let Some(end) = self.rest().find("-->") {
                    self.pos += end + 3;
                } else {
                    self.pos = self.src.len();
                    break;
                }
            } else if self.rest().starts_with("<!DOCTYPE") || self.rest().starts_with("<!doctype") {
                if let Some(end) = self.rest().find('>') {
                    self.pos += end + 1;
                } else {
                    self.pos = self.src.len();
                    break;
                }
            }
            if self.pos == before {
                break;
            }
        }
    }

    fn parse_document(&mut self) -> Result<PlistValue, String> {
        self.skip_ws_and_misc();
        if self.rest().starts_with("<plist") {
            let (tag, self_closing) = self.read_open_tag()?;
            if tag != "plist" {
                return Err(format!("unexpected root tag <{tag}>"));
            }
            if self_closing {
                return Ok(PlistValue::empty_dict());
            }
            self.skip_ws_and_misc();
            if self.rest().starts_with("</plist") {
                return Ok(PlistValue::empty_dict());
            }
            let val = self.parse_value(0)?;
            return Ok(val);
        }
        self.parse_value(0)
    }

    fn read_open_tag(&mut self) -> Result<(String, bool), String> {
        self.skip_ws_and_misc();
        if !self.rest().starts_with('<') {
            return Err("expected '<'".to_string());
        }
        self.pos += 1;
        let Some(gt) = self.rest().find('>') else {
            return Err("unterminated tag".to_string());
        };
        let inside = &self.rest()[..gt];
        self.pos += gt + 1;

        let trimmed = inside.trim();
        let self_closing = trimmed.ends_with('/');
        let body = if self_closing {
            trimmed[..trimmed.len() - 1].trim()
        } else {
            trimmed
        };
        let name = body
            .split(|c: char| c.is_whitespace())
            .next()
            .unwrap_or("")
            .to_string();
        Ok((name, self_closing))
    }

    fn read_close_tag(&mut self, expected: &str) -> Result<(), String> {
        self.skip_ws_and_misc();
        if !self.rest().starts_with("</") {
            return Err(format!("expected </{expected}>"));
        }
        self.pos += 2;
        let Some(gt) = self.rest().find('>') else {
            return Err("unterminated close tag".to_string());
        };
        let name = self.rest()[..gt].trim();
        self.pos += gt + 1;
        if name != expected {
            return Err(format!("mismatched close tag </{name}> (expected </{expected}>)"));
        }
        Ok(())
    }

    fn read_text_until_close(&mut self, tag: &str) -> Result<String, String> {
        let mut raw = String::new();
        let close_needle = format!("</{tag}");
        while !self.rest().is_empty() {
            if self.rest().starts_with(&close_needle) {
                self.read_close_tag(tag)?;
                return Ok(raw);
            }
            if self.rest().starts_with("<![CDATA[") {
                self.pos += 9;
                if let Some(end) = self.rest().find("]]>") {
                    raw.push_str(&self.rest()[..end]);
                    self.pos += end + 3;
                    continue;
                } else {
                    return Err("unterminated CDATA".to_string());
                }
            }
            if self.rest().starts_with("<!--") {
                if let Some(end) = self.rest().find("-->") {
                    self.pos += end + 3;
                    continue;
                } else {
                    return Err("unterminated comment".to_string());
                }
            }
            if let Some(lt) = self.rest().find('<') {
                if lt > 0 {
                    raw.push_str(&unescape_xml(&self.rest()[..lt]));
                    self.pos += lt;
                } else {
                    return Err(format!("unexpected nested '<' inside <{tag}>"));
                }
            } else {
                return Err(format!("missing </{tag}>"));
            }
        }
        Err(format!("EOF waiting for </{tag}>"))
    }

    fn parse_value(&mut self, depth: usize) -> Result<PlistValue, String> {
        if depth > 64 {
            return Err("plist nesting too deep".to_string());
        }
        let (tag, self_closing) = self.read_open_tag()?;
        match tag.as_str() {
            "string" | "integer" | "real" | "date" | "data" => {
                if self_closing {
                    Ok(PlistValue::String(String::new()))
                } else {
                    Ok(PlistValue::String(self.read_text_until_close(&tag)?))
                }
            }
            "true" => {
                if !self_closing {
                    let _ = self.read_text_until_close("true");
                }
                Ok(PlistValue::String("true".to_string()))
            }
            "false" => {
                if !self_closing {
                    let _ = self.read_text_until_close("false");
                }
                Ok(PlistValue::String("false".to_string()))
            }
            "array" => {
                if self_closing {
                    return Ok(PlistValue::Array(Vec::new()));
                }
                let mut items = Vec::new();
                loop {
                    self.skip_ws_and_misc();
                    if self.rest().starts_with("</array") {
                        self.read_close_tag("array")?;
                        break;
                    }
                    if self.rest().is_empty() {
                        return Err("EOF inside <array>".to_string());
                    }
                    items.push(self.parse_value(depth + 1)?);
                }
                Ok(PlistValue::Array(items))
            }
            "dict" => {
                if self_closing {
                    return Ok(PlistValue::empty_dict());
                }
                let mut map = BTreeMap::new();
                loop {
                    self.skip_ws_and_misc();
                    if self.rest().starts_with("</dict") {
                        self.read_close_tag("dict")?;
                        break;
                    }
                    if self.rest().is_empty() {
                        return Err("EOF inside <dict>".to_string());
                    }
                    let (ktag, kself) = self.read_open_tag()?;
                    if ktag != "key" {
                        return Err(format!("expected <key> inside <dict>, got <{ktag}>"));
                    }
                    let key = if kself {
                        String::new()
                    } else {
                        self.read_text_until_close("key")?
                    };
                    let val = self.parse_value(depth + 1)?;
                    map.insert(key, val);
                }
                Ok(PlistValue::Dict(map))
            }
            other => Err(format!("unsupported plist element <{other}>")),
        }
    }
}

fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi) = s[i..].find(';') {
                let entity = &s[i + 1..i + semi];
                let decoded = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    e if e.starts_with("#x") || e.starts_with("#X") => {
                        u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32)
                    }
                    e if e.starts_with('#') => e[1..].parse::<u32>().ok().and_then(char::from_u32),
                    _ => None,
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    i += semi + 1;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plist_roundtrip_and_entities() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <!-- comment -->
  <key>PrimaryInputMethod</key>
  <string>SmartMandarin</string>
  <key>ActivatedOutputFilters</key>
  <array>
    <string>ChineseCharacterConvertor-TC2SC</string>
  </array>
  <key>AmpTest</key>
  <string>A &amp; B &lt;C&gt;</string>
  <key>FlagTrue</key>
  <true/>
</dict>
</plist>"#;
        let parsed = parse_plist_str(xml).expect("parse ok");
        assert_eq!(parsed.get_str("PrimaryInputMethod"), Some("SmartMandarin"));
        assert_eq!(
            parsed.get_string_array("ActivatedOutputFilters"),
            vec!["ChineseCharacterConvertor-TC2SC"]
        );
        assert_eq!(parsed.get_str("AmpTest"), Some("A & B <C>"));
        assert!(parsed.get_bool("FlagTrue", false));

        let serialized = serialize_plist(&parsed);
        let reparsed = parse_plist_str(&serialized).expect("reparse ok");
        assert_eq!(parsed, reparsed);
    }
}
