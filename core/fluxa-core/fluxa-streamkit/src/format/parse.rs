use super::*;

pub(super) fn find_ref_end(chars: &[char], start: usize) -> Option<usize> {
    let (mut depth, mut paren, mut bracket) = (1usize, 0usize, 0usize);
    let (mut in_single, mut in_double) = (false, false);
    let mut i = start;
    while i < chars.len() {
        let c = chars[i];
        let top_level = depth == 1;
        if in_single {
            if c == '\'' {
                in_single = false;
            }
        } else if in_double {
            if c == '\\' {
                i += 1;
            } else if c == '"' && top_level {
                in_double = false;
            } else if c == '{' {
                depth += 1;
            } else if c == '}' {
                depth -= 1;
            }
        } else {
            match c {
                '\'' if paren > 0 || top_level => in_single = true,
                '"' if bracket > 0 && top_level => in_double = true,
                '(' if top_level => paren += 1,
                ')' if top_level => paren = paren.saturating_sub(1),
                '[' if top_level => bracket += 1,
                ']' if top_level => bracket = bracket.saturating_sub(1),
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

pub(super) fn parse_nodes(text: &str, depth: usize) -> Vec<Node> {
    if depth > MAX_DEPTH {
        return vec![Node::Text(text.to_string())];
    }
    let chars: Vec<char> = text.chars().collect();
    let mut nodes = Vec::new();
    let mut buf = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '{' {
            buf.push(chars[i]);
            i += 1;
            continue;
        }
        if chars.get(i + 1) == Some(&'?')
            && let Some(end) = find_optional_end(&chars, i + 2)
        {
            if !buf.is_empty() {
                nodes.push(Node::Text(std::mem::take(&mut buf)));
            }
            let inner: String = chars[i + 2..end].iter().collect();
            nodes.push(Node::Optional(parse_nodes(&inner, depth + 1)));
            i = end + 2;
            continue;
        }
        match find_ref_end(&chars, i + 1) {
            Some(end) => {
                let body: String = chars[i + 1..end].iter().collect();
                if !buf.is_empty() {
                    nodes.push(Node::Text(std::mem::take(&mut buf)));
                }
                match parse_ref(&body, depth) {
                    Some(node) => nodes.push(node),
                    None => nodes.push(Node::Text(format!("{{{body}}}"))),
                }
                i = end + 1;
            }
            None => {
                buf.push('{');
                i += 1;
            }
        }
    }
    if !buf.is_empty() {
        nodes.push(Node::Text(buf));
    }
    nodes
}

pub(super) fn find_optional_end(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut i = start;
    while i < chars.len() {
        if chars[i] == '{' && chars.get(i + 1) == Some(&'?') {
            depth += 1;
            i += 2;
            continue;
        }
        if chars[i] == '?' && chars.get(i + 1) == Some(&'}') {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    None
}

pub(super) fn split_top(text: &str, sep: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let sep_chars: Vec<char> = sep.chars().collect();
    let mut parts = Vec::new();
    let mut cur = String::new();
    let (mut paren, mut brace) = (0usize, 0usize);
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                cur.push(c);
            }
            None => {
                if (c == '\'' || c == '"') && (paren > 0 || cur.is_empty()) {
                    quote = Some(c);
                    cur.push(c);
                } else if c == '(' {
                    paren += 1;
                    cur.push(c);
                } else if c == ')' {
                    paren = paren.saturating_sub(1);
                    cur.push(c);
                } else if c == '{' {
                    brace += 1;
                    cur.push(c);
                } else if c == '}' {
                    brace = brace.saturating_sub(1);
                    cur.push(c);
                } else if paren == 0 && brace == 0 && chars[i..].starts_with(&sep_chars) {
                    parts.push(std::mem::take(&mut cur));
                    i += sep_chars.len();
                    continue;
                } else {
                    cur.push(c);
                }
            }
        }
        i += 1;
    }
    parts.push(cur);
    parts
}

pub(super) fn unquote(text: &str) -> String {
    let t = text.trim();
    for q in ['\'', '"'] {
        if t.len() >= 2 && t.starts_with(q) && t.ends_with(q) {
            return t[1..t.len() - 1].to_string();
        }
    }
    t.to_string()
}

pub(super) fn parse_call(item: &str) -> Call {
    let item = item.trim();
    match item.find('(') {
        Some(open) if item.ends_with(')') => {
            let name = item[..open].trim().to_string();
            let inner = &item[open + 1..item.len() - 1];
            let args = if inner.trim().is_empty() {
                Vec::new()
            } else {
                split_top(inner, ",")
                    .into_iter()
                    .map(|a| {
                        let a = a.trim();
                        if a.starts_with('{') && a.ends_with('}') && a.len() > 2 {
                            Arg::Reference(a[1..a.len() - 1].trim().to_lowercase())
                        } else {
                            Arg::Text(unquote(a))
                        }
                    })
                    .collect()
            };
            Call { name, args }
        }
        _ => Call {
            name: item.to_string(),
            args: Vec::new(),
        },
    }
}

pub(super) fn parse_branches(text: &str, depth: usize) -> Option<Branches> {
    let parts = split_top(text, "||");
    let branch = |p: &str| -> Vec<Node> {
        let t = p.trim();
        let inner = if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
            &t[1..t.len() - 1]
        } else {
            t
        };
        parse_nodes(&inner.replace("\\\"", "\""), depth + 1)
    };
    let mut it = parts.iter();
    let when_true = branch(it.next()?);
    Some(Branches {
        when_true,
        when_false: it.next().map(|p| branch(p)),
        when_missing: it.next().map(|p| branch(p)),
    })
}

pub(super) fn parse_ref(body: &str, depth: usize) -> Option<Node> {
    let chars: Vec<char> = body.chars().collect();
    let mut head_end = chars.len();
    let mut branches = None;
    let mut bracket_start = None;
    let (mut paren, mut quote) = (0usize, None::<char>);
    let mut brace = 0usize;
    for (i, &c) in chars.iter().enumerate() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '\'' if paren > 0 || i == 0 || chars.get(i.wrapping_sub(1)) == Some(&':') => {
                    quote = Some(c)
                }
                '(' => paren += 1,
                ')' => paren = paren.saturating_sub(1),
                '{' => brace += 1,
                '}' => brace = brace.saturating_sub(1),
                '[' if paren == 0 && brace == 0 => {
                    bracket_start = Some(i);
                    break;
                }
                _ => {}
            },
        }
    }
    if let Some(start) = bracket_start {
        head_end = start;
        let close = chars.iter().rposition(|c| *c == ']')?;
        let inner: String = chars[start + 1..close].iter().collect();
        branches = parse_branches(&inner, depth);
    }
    let head: String = chars[..head_end].iter().collect();
    let mut groups = Vec::new();
    let mut pending_op: Option<String> = None;
    let mut current: Option<Group> = None;
    for (idx, item) in split_top(&head, "::").into_iter().enumerate() {
        let trimmed = item.trim();
        if idx == 0 {
            current = Some(Group {
                op: None,
                source: parse_source(trimmed),
                steps: Vec::new(),
            });
            continue;
        }
        let lower = trimmed.to_lowercase();
        if matches!(lower.as_str(), "and" | "or" | "xor") {
            if let Some(g) = current.take() {
                groups.push(g);
            }
            pending_op = Some(lower);
            continue;
        }
        match (&mut current, pending_op.take()) {
            (None, op) => {
                current = Some(Group {
                    op,
                    source: parse_source(trimmed),
                    steps: Vec::new(),
                });
            }
            (Some(g), _) => g.steps.push(parse_call(trimmed)),
        }
    }
    if let Some(g) = current {
        groups.push(g);
    }
    (!groups.is_empty()).then_some(Node::Ref { groups, branches })
}

pub(super) fn parse_source(text: &str) -> Source {
    let t = text.trim();
    if t.starts_with('\'') || t.starts_with('"') {
        Source::Literal(unquote(t))
    } else {
        Source::Var(t.to_lowercase().replace(char::is_whitespace, ""))
    }
}
