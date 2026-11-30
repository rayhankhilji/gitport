//! Surgical edits to JSON / JSONC files (comments, trailing commas) that leave every byte outside
//! the edited member untouched, so users' comments and formatting in client configs survive.

use anyhow::{bail, Result};
use serde_json::Value;

#[derive(Debug)]
struct Member {
    key: String,
    /// Start of the key's opening quote.
    start: usize,
    value: Node,
}

#[derive(Debug)]
struct Node {
    start: usize,
    end: usize,
    members: Option<Vec<Member>>, // Some for objects
    items: Option<Vec<Node>>,     // Some for arrays
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        loop {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.s[self.i..].starts_with(b"//") {
                while self.i < self.s.len() && self.s[self.i] != b'\n' {
                    self.i += 1;
                }
            } else if self.s[self.i..].starts_with(b"/*") {
                match find(self.s, self.i + 2, b"*/") {
                    Some(e) => self.i = e + 2,
                    None => self.i = self.s.len(),
                }
            } else {
                return;
            }
        }
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn string(&mut self) -> Result<String> {
        let start = self.i;
        self.i += 1;
        while self.i < self.s.len() {
            match self.s[self.i] {
                b'\\' => self.i += 2,
                b'"' => {
                    self.i += 1;
                    let raw = std::str::from_utf8(&self.s[start..self.i])?;
                    return Ok(serde_json::from_str(raw)?);
                }
                _ => self.i += 1,
            }
        }
        bail!("unterminated string")
    }
    fn value(&mut self) -> Result<Node> {
        self.ws();
        let start = self.i;
        match self.peek() {
            Some(b'{') => {
                self.i += 1;
                let mut members = vec![];
                loop {
                    self.ws();
                    match self.peek() {
                        Some(b'}') => {
                            self.i += 1;
                            break;
                        }
                        Some(b',') => self.i += 1,
                        Some(b'"') => {
                            let mstart = self.i;
                            let key = self.string()?;
                            self.ws();
                            if self.peek() != Some(b':') {
                                bail!("expected ':' at byte {}", self.i);
                            }
                            self.i += 1;
                            let value = self.value()?;
                            members.push(Member {
                                key,
                                start: mstart,
                                value,
                            });
                        }
                        _ => bail!("unexpected character at byte {} in object", self.i),
                    }
                }
                Ok(Node {
                    start,
                    end: self.i,
                    members: Some(members),
                    items: None,
                })
            }
            Some(b'[') => {
                self.i += 1;
                let mut items = vec![];
                loop {
                    self.ws();
                    match self.peek() {
                        Some(b']') => {
                            self.i += 1;
                            break;
                        }
                        Some(b',') => self.i += 1,
                        Some(_) => items.push(self.value()?),
                        None => bail!("unterminated array"),
                    }
                }
                Ok(Node {
                    start,
                    end: self.i,
                    members: None,
                    items: Some(items),
                })
            }
            Some(b'"') => {
                self.string()?;
                Ok(Node {
                    start,
                    end: self.i,
                    members: None,
                    items: None,
                })
            }
            Some(_) => {
                while self.i < self.s.len() && !b",}] \t\r\n/".contains(&self.s[self.i]) {
                    self.i += 1;
                }
                if self.i == start {
                    bail!("unexpected character at byte {start}");
                }
                Ok(Node {
                    start,
                    end: self.i,
                    members: None,
                    items: None,
                })
            }
            None => bail!("unexpected end of input"),
        }
    }
}

fn find(s: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    (from..=s.len().saturating_sub(pat.len())).find(|&i| s[i..].starts_with(pat))
}

fn parse(text: &str) -> Result<Node> {
    let mut p = P {
        s: text.as_bytes(),
        i: 0,
    };
    let n = p.value()?;
    if n.members.is_none() {
        bail!("top level is not an object");
    }
    Ok(n)
}

/// Parse JSONC into a serde Value (comments and trailing commas allowed).
pub fn to_value(text: &str) -> Result<Value> {
    if text.trim().is_empty() {
        return Ok(serde_json::json!({}));
    }
    let root = parse(text)?;
    build(text, &root)
}

fn build(text: &str, n: &Node) -> Result<Value> {
    if let Some(ms) = &n.members {
        let mut m = serde_json::Map::new();
        for mem in ms {
            m.insert(mem.key.clone(), build(text, &mem.value)?);
        }
        return Ok(Value::Object(m));
    }
    if let Some(items) = &n.items {
        return Ok(Value::Array(
            items
                .iter()
                .map(|i| build(text, i))
                .collect::<Result<_>>()?,
        ));
    }
    let raw = &text[n.start..n.end];
    Ok(serde_json::from_str(raw)?)
}

fn line_indent(text: &str, pos: usize) -> String {
    let line_start = text[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0);
    text[line_start..pos]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

fn indent_unit(text: &str) -> String {
    for line in text.lines() {
        let ind: String = line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        if !ind.is_empty() {
            return ind;
        }
    }
    "  ".into()
}

/// Pretty-print `v`, indenting continuation lines with `base`.
fn pretty(v: &Value, base: &str, unit: &str) -> String {
    let s = serde_json::to_string_pretty(v).unwrap_or_default();
    let s = if unit != "  " {
        s.lines()
            .map(|l| {
                let n = l.chars().take_while(|c| *c == ' ').count() / 2;
                format!("{}{}", unit.repeat(n), &l[n * 2..])
            })
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        s
    };
    s.replace('\n', &format!("\n{base}"))
}

fn member_text(key: &str, v: &Value, base: &str, unit: &str) -> String {
    format!(
        "{}: {}",
        serde_json::to_string(key).unwrap(),
        pretty(v, base, unit)
    )
}

/// Insert `key: v` as the first member of the object at `obj`.
fn insert_member(text: &str, obj: &Node, key: &str, v: &Value, unit: &str) -> String {
    let ms = obj.members.as_ref().unwrap();
    if let Some(first) = ms.first() {
        let ind = line_indent(text, first.start);
        let ins = format!("{},\n{ind}", member_text(key, v, &ind, unit));
        format!("{}{}{}", &text[..first.start], ins, &text[first.start..])
    } else {
        let outer = line_indent(text, obj.start);
        let ind = format!("{outer}{unit}");
        let body = format!("{{\n{ind}{}\n{outer}}}", member_text(key, v, &ind, unit));
        format!("{}{}{}", &text[..obj.start], body, &text[obj.end..])
    }
}

/// Set `path..., name` = `v`, creating intermediate objects. Untouched bytes are preserved.
pub fn upsert(text: &str, path: &[String], name: &str, v: &Value) -> Result<String> {
    if text.trim().is_empty() {
        let mut nested = Value::Object([(name.to_string(), v.clone())].into_iter().collect());
        for k in path.iter().rev() {
            nested = Value::Object([(k.clone(), nested)].into_iter().collect());
        }
        return Ok(serde_json::to_string_pretty(&nested)? + "\n");
    }
    let unit = indent_unit(text);
    let root = parse(text)?;
    let mut cur = &root;
    let keys: Vec<&str> = path
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(name))
        .collect();
    for (depth, k) in keys.iter().enumerate() {
        let ms = cur.members.as_ref().unwrap();
        match ms.iter().find(|m| m.key == *k) {
            Some(m) if depth == keys.len() - 1 => {
                let base = line_indent(text, m.start);
                return Ok(format!(
                    "{}{}{}",
                    &text[..m.value.start],
                    pretty(v, &base, &unit),
                    &text[m.value.end..]
                ));
            }
            Some(m) => {
                if m.value.members.is_none() {
                    bail!("`{k}` is not an object");
                }
                cur = &m.value;
            }
            None => {
                let mut nested = v.clone();
                for kk in keys[depth + 1..].iter().rev() {
                    nested = Value::Object([(kk.to_string(), nested)].into_iter().collect());
                }
                return Ok(insert_member(text, cur, k, &nested, &unit));
            }
        }
    }
    unreachable!()
}

/// Remove `path..., name`. Returns None if it wasn't there.
pub fn remove(text: &str, path: &[String], name: &str) -> Result<Option<String>> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let root = parse(text)?;
    let mut cur = &root;
    for k in path {
        match cur.members.as_ref().unwrap().iter().find(|m| m.key == *k) {
            Some(m) if m.value.members.is_some() => cur = &m.value,
            _ => return Ok(None),
        }
    }
    let ms = cur.members.as_ref().unwrap();
    let Some(idx) = ms.iter().position(|m| m.key == name) else {
        return Ok(None);
    };
    let m = &ms[idx];
    let b = text.as_bytes();
    let (mut start, mut end) = (m.start, m.value.end);
    // swallow the following comma, or else the preceding one
    let mut j = end;
    let mut p = P { s: b, i: j };
    p.ws();
    if p.peek() == Some(b',') {
        end = p.i + 1;
    } else if idx > 0 {
        let prev_end = ms[idx - 1].value.end;
        if let Some(c) = text[prev_end..start].find(',') {
            start = prev_end + c;
        }
    }
    // remove the now-empty line(s)
    let ls = text[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    if text[ls..start].trim().is_empty() {
        j = end;
        while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
            j += 1;
        }
        if j < b.len() && b[j] == b'\n' {
            start = ls;
            end = j + 1;
        }
    }
    Ok(Some(format!("{}{}", &text[..start], &text[end..])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ZED: &str = r#"// Zed settings
{
  "theme": "One Dark", // my theme
  /* block comment */
  "context_servers": {
    "existing": { "command": "x", "args": [], },
  },
}
"#;

    #[test]
    fn upsert_preserves_comments() {
        let path = vec!["context_servers".to_string()];
        let out = upsert(
            ZED,
            &path,
            "git",
            &json!({"command": "/bin/gitport", "args": ["run", "git"]}),
        )
        .unwrap();
        assert!(
            out.contains("// my theme")
                && out.contains("/* block comment */")
                && out.starts_with("// Zed settings"),
            "{out}"
        );
        let v = to_value(&out).unwrap();
        assert_eq!(v["context_servers"]["git"]["args"][1], "git");
        assert_eq!(v["context_servers"]["existing"]["command"], "x");
        // replace in place
        let out2 = upsert(&out, &path, "git", &json!({"command": "/new"})).unwrap();
        assert_eq!(
            to_value(&out2).unwrap()["context_servers"]["git"]["command"],
            "/new"
        );
        assert_eq!(out2.matches("\"git\"").count(), 1);
        // remove restores the original
        let back = remove(&out2, &path, "git").unwrap().unwrap();
        assert_eq!(back, ZED);
        assert!(remove(&back, &path, "nope").unwrap().is_none());
    }

    #[test]
    fn creates_missing_parents_and_handles_empty() {
        let out = upsert(
            "{\n  \"a\": 1\n}\n",
            &["mcpServers".into()],
            "t",
            &json!({"command": "c"}),
        )
        .unwrap();
        assert_eq!(to_value(&out).unwrap()["mcpServers"]["t"]["command"], "c");
        assert_eq!(to_value(&out).unwrap()["a"], 1);
        let out = upsert("{}", &["servers".into()], "t", &json!({"command": "c"})).unwrap();
        assert_eq!(to_value(&out).unwrap()["servers"]["t"]["command"], "c");
        let out = upsert("", &["x".into(), "y".into()], "t", &json!(1)).unwrap();
        assert_eq!(to_value(&out).unwrap()["x"]["y"]["t"], 1);
        let out = upsert("{\"s\": {}}", &["s".into()], "t", &json!(1)).unwrap();
        assert_eq!(to_value(&out).unwrap()["s"]["t"], 1);
    }

    #[test]
    fn remove_middle_and_last_members() {
        let t = "{\n  \"s\": {\n    \"a\": 1,\n    \"b\": 2,\n    \"c\": 3\n  }\n}\n";
        let p = vec!["s".to_string()];
        let mid = remove(t, &p, "b").unwrap().unwrap();
        assert_eq!(to_value(&mid).unwrap()["s"], json!({"a": 1, "c": 3}));
        let last = remove(t, &p, "c").unwrap().unwrap();
        assert_eq!(to_value(&last).unwrap()["s"], json!({"a": 1, "b": 2}));
        assert!(!last.contains("2,\n  }"), "dangling comma: {last}");
    }

    #[test]
    fn strings_with_comment_markers() {
        let t = r#"{"url": "http://x//y", "s": {}}"#;
        assert_eq!(to_value(t).unwrap()["url"], "http://x//y");
    }
}
