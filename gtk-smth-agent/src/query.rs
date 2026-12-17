//! Targets: an id (`17`) or a query: `button "Open"`, `"Open"`, `list-item "17 *"` (a
//! glob: `*` any text, `?` one character), `>` for "inside":
//! `list-item "17 *" > button "Open"`, and an id as a part: `[17] > button "Open"`.

use crate::tree::{Node, Snapshot};

#[derive(Debug, Default, PartialEq)]
pub struct Segment {
    role: Option<String>,
    name: Option<String>,
    id: Option<u64>,
}

/// A parsed target.
#[derive(Debug, PartialEq)]
pub enum Target {
    Id(u64),
    Query(Vec<Segment>),
}

/// The target in `text`, or what is wrong with it.
pub fn parse(text: &str) -> Result<Target, String> {
    let t = text.trim();
    if let Ok(id) = t
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<u64>()
    {
        return Ok(Target::Id(id));
    }
    let mut segments = vec![Segment::default()];
    let mut chars = t.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            ' ' | '\t' => {
                chars.next();
            }
            '>' => {
                chars.next();
                segments.push(Segment::default());
            }
            '[' => {
                chars.next();
                let mut digits = String::new();
                loop {
                    match chars.next() {
                        Some(']') => break,
                        Some(c) if c.is_ascii_digit() => digits.push(c),
                        _ => return Err(format!("expected `[id]` in {text:?}")),
                    }
                }
                let seg = segments.last_mut().expect("one at least");
                if seg.role.is_some() || seg.name.is_some() || seg.id.is_some() {
                    return Err(format!("an id stands alone in its part of {text:?}"));
                }
                seg.id = Some(
                    digits
                        .parse()
                        .map_err(|_| format!("a bad id in {text:?}"))?,
                );
            }
            '"' => {
                chars.next();
                let mut name = String::new();
                loop {
                    match chars.next() {
                        Some('\\') => name.extend(chars.next()),
                        Some('"') => break,
                        Some(c) => name.push(c),
                        None => return Err(format!("unclosed quote in {text:?}")),
                    }
                }
                let seg = segments.last_mut().expect("one at least");
                if seg.name.is_some() || seg.id.is_some() {
                    return Err(format!("two names in one part of {text:?}"));
                }
                seg.name = Some(name);
            }
            c if c.is_ascii_alphabetic() => {
                let mut role = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_ascii_alphanumeric() || c == '-' {
                        role.push(c);
                        chars.next();
                    } else {
                        break;
                    }
                }
                let seg = segments.last_mut().expect("one at least");
                if seg.role.is_some() || seg.name.is_some() || seg.id.is_some() {
                    return Err(format!("expected `role \"name\"` in {text:?}"));
                }
                seg.role = Some(role);
            }
            c => return Err(format!("unexpected {c:?} in {text:?}")),
        }
    }
    if segments
        .iter()
        .any(|s| s.role.is_none() && s.name.is_none() && s.id.is_none())
    {
        return Err(format!("an empty part in {text:?}"));
    }
    Ok(Target::Query(segments))
}

/// Whether `text` matches the glob `pattern` (`*`, `?`), whole.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn matches(seg: &Segment, n: &Node) -> bool {
    seg.id.is_none_or(|id| id == n.id)
        && seg.role.as_ref().is_none_or(|r| *r == n.role)
        && seg.name.as_ref().is_none_or(|p| glob(p, &n.name))
}

/// The nodes of `snap` a query matches.
pub fn find<'a>(snap: &'a Snapshot, segments: &[Segment]) -> Vec<&'a Node> {
    let Some((last, outer)) = segments.split_last() else {
        return Vec::new();
    };
    snap.flat()
        .into_iter()
        .filter(|(n, _, _)| matches(last, n))
        .filter(|(_, _, path)| {
            // Each outer part matches an ancestor, outermost first, in order.
            let mut k = 0;
            for a in path {
                if k < outer.len() && matches(&outer[k], a) {
                    k += 1;
                }
            }
            k == outer.len()
        })
        .map(|(n, _, _)| n)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob("17 *", "17 Amber falcon"));
        assert!(!glob("17 *", "170 Amber"));
        assert!(glob("*falcon", "17 Amber falcon"));
        assert!(glob("1?", "17"));
        assert!(glob("", ""));
        assert!(!glob("", "x"));
        assert!(glob("*", ""));
    }

    #[test]
    fn targets() {
        assert_eq!(parse("17"), Ok(Target::Id(17)));
        assert_eq!(parse("[17]"), Ok(Target::Id(17)));
        assert_eq!(
            parse(r#"list-item "17 *" > button "Open""#),
            Ok(Target::Query(vec![
                Segment {
                    role: Some("list-item".into()),
                    name: Some("17 *".into()),
                    id: None
                },
                Segment {
                    role: Some("button".into()),
                    name: Some("Open".into()),
                    id: None
                },
            ]))
        );
        assert_eq!(
            parse(r#""say \"hi\"""#),
            Ok(Target::Query(vec![Segment {
                role: None,
                name: Some("say \"hi\"".into()),
                id: None
            }]))
        );
        assert_eq!(
            parse(r#"[22] > button "Open""#),
            Ok(Target::Query(vec![
                Segment {
                    role: None,
                    name: None,
                    id: Some(22)
                },
                Segment {
                    role: Some("button".into()),
                    name: Some("Open".into()),
                    id: None
                },
            ]))
        );
        assert!(parse("[x] > button").is_err());
        assert!(parse("button >").is_err());
        assert!(parse(r#""open"#).is_err());
    }
}
