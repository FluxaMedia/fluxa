use super::*;

pub(super) fn bytes_text(
    n: f64,
    base: f64,
    units: &[&str; 5],
    rounded: bool,
    concise: bool,
) -> String {
    if n <= 0.0 {
        return format!("0 {}", units[0]);
    }
    let i = ((n.ln() / base.ln()).floor().max(0.0) as usize).min(4);
    let v = n / base.powi(i as i32);
    let body = if rounded {
        format!("{}", v.round() as i64)
    } else if concise {
        if v >= 100.0 {
            format!("{}", v.round() as i64)
        } else if v >= 10.0 {
            trim_decimals(v, 1)
        } else {
            trim_decimals(v, 2)
        }
    } else {
        trim_decimals(v, 2)
    };
    format!("{body} {}", units[i])
}

pub(super) fn trim_decimals(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

pub(super) fn bitrate_text(n: f64, rounded: bool, concise: bool) -> String {
    if !n.is_finite() || n <= 0.0 {
        return "0 bps".into();
    }
    bytes_text(
        n,
        1000.0,
        &["bps", "Kbps", "Mbps", "Gbps", "Tbps"],
        rounded,
        concise,
    )
}

pub(super) fn time_text(ms: f64) -> String {
    let total = (ms / 1000.0).floor().max(0.0) as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(format!("{h}h"));
    }
    if m > 0 || (h > 0 && s > 0) {
        parts.push(format!("{m}m"));
    }
    if s > 0 || parts.is_empty() {
        parts.push(format!("{s}s"));
    }
    parts.join(":")
}

pub(super) fn smallcaps(c: char) -> char {
    match c.to_ascii_lowercase() {
        'a' => 'ᴀ',
        'b' => 'ʙ',
        'c' => 'ᴄ',
        'd' => 'ᴅ',
        'e' => 'ᴇ',
        'f' => 'ꜰ',
        'g' => 'ɢ',
        'h' => 'ʜ',
        'i' => 'ɪ',
        'j' => 'ᴊ',
        'k' => 'ᴋ',
        'l' => 'ʟ',
        'm' => 'ᴍ',
        'n' => 'ɴ',
        'o' => 'ᴏ',
        'p' => 'ᴘ',
        'q' => 'ǫ',
        'r' => 'ʀ',
        's' => 'ꜱ',
        't' => 'ᴛ',
        'u' => 'ᴜ',
        'v' => 'ᴠ',
        'w' => 'ᴡ',
        'x' => 'x',
        'y' => 'ʏ',
        'z' => 'ᴢ',
        _ => c,
    }
}

pub(super) fn digit_map(c: char, table: &[char; 10]) -> char {
    c.to_digit(10).map_or(c, |d| table[d as usize])
}

pub(super) const SUB: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];

pub(super) const SUP: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];

pub(super) fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn error_marker(value: &Val, name: &str) -> Val {
    Val::Str(format!(
        "{{unknown_{}_modifier({name})}}",
        value.type_name()
    ))
}

pub(super) fn compare_text(value: &Val, op: char, rhs: &str) -> bool {
    match (value, op) {
        (Val::Num(n), '=') => rhs
            .parse::<f64>()
            .is_ok_and(|r| (*n - r).abs() < f64::EPSILON),
        (Val::Num(n), '>') => rhs.parse::<f64>().is_ok_and(|r| *n > r),
        (Val::Num(n), '<') => rhs.parse::<f64>().is_ok_and(|r| *n < r),
        (Val::Str(s), '=') => s.eq_ignore_ascii_case(rhs),
        (Val::Str(s), '$') => s.to_lowercase().starts_with(&rhs.to_lowercase()),
        (Val::Str(s), '^') => s.to_lowercase().ends_with(&rhs.to_lowercase()),
        (Val::Str(s), '~') => s.to_lowercase().contains(&rhs.to_lowercase()),
        (Val::List(l), '=') => l.iter().any(|v| v.render().eq_ignore_ascii_case(rhs)),
        (Val::List(l), '$') => l
            .first()
            .is_some_and(|v| v.render().eq_ignore_ascii_case(rhs)),
        (Val::List(l), '^') => l
            .last()
            .is_some_and(|v| v.render().eq_ignore_ascii_case(rhs)),
        (Val::List(l), '~') => l
            .iter()
            .any(|v| v.render().to_lowercase().contains(&rhs.to_lowercase())),
        (Val::Bool(b), '=') => b.to_string().eq_ignore_ascii_case(rhs),
        _ => false,
    }
}

pub(super) fn apply(value: Val, call: &Call, vars: &dyn Fn(&str) -> Val) -> Val {
    let name = call.name.as_str();
    let lower = name.to_lowercase();
    let texts = || -> Vec<String> {
        call.args
            .iter()
            .flat_map(|a| resolve_arg(a, vars))
            .collect()
    };
    let first = || texts().into_iter().next().unwrap_or_default();

    if lower == "default" {
        return if value.is_missing() {
            Val::Str(first())
        } else {
            value
        };
    }
    if lower == "string" {
        return if value.is_missing() {
            value
        } else {
            Val::Str(value.render())
        };
    }
    if value.is_missing() {
        return Val::Missing;
    }
    if let Val::Items(items) = &value {
        return items_modifier(items, &lower, &texts(), &value, name, vars);
    }
    match lower.as_str() {
        "istrue" => return Val::Bool(matches!(value, Val::Bool(true))),
        "isfalse" => return Val::Bool(matches!(value, Val::Bool(false))),
        "exists" => {
            return Val::Bool(match &value {
                Val::Str(s) => !s.is_empty(),
                Val::List(l) => !l.is_empty(),
                _ => true,
            });
        }
        "in" => {
            let rendered = value.render().to_lowercase();
            return Val::Bool(texts().iter().any(|t| t.to_lowercase() == rendered));
        }
        _ => {}
    }
    for op in ['>', '<', '=', '$', '^', '~'] {
        if let Some(rest) = name.strip_prefix(op) {
            if let Some(eq_rest) = rest.strip_prefix('=').filter(|_| op == '>' || op == '<') {
                let rhs = eq_rest.trim();
                return Val::Bool(compare_text(&value, op, rhs) || compare_text(&value, '=', rhs));
            }
            return Val::Bool(compare_text(&value, op, unquote(rest).trim()));
        }
    }
    match (&value, lower.as_str()) {
        (Val::Str(s), "upper") => Val::Str(s.to_uppercase()),
        (Val::Str(s), "lower") => Val::Str(s.to_lowercase()),
        (Val::Str(s), "trim") => {
            let chars = first();
            if chars.is_empty() {
                Val::Str(s.trim().to_string())
            } else {
                Val::Str(s.trim_matches(|c| chars.contains(c)).to_string())
            }
        }
        (Val::Str(s), "title") => Val::Str(title_case(s)),
        (Val::Str(s), "smallcaps") => Val::Str(s.chars().map(smallcaps).collect()),
        (Val::Str(s), "subscript") => Val::Str(s.chars().map(|c| digit_map(c, &SUB)).collect()),
        (Val::Str(s), "superscript") => Val::Str(s.chars().map(|c| digit_map(c, &SUP)).collect()),
        (Val::Str(s), "reverse") => Val::Str(s.chars().rev().collect()),
        (Val::Str(s), "length") => Val::Num(s.chars().count() as f64),
        (Val::Str(s), "truncate") => {
            let n: usize = first().parse().unwrap_or(usize::MAX);
            if s.chars().count() > n {
                Val::Str(s.chars().take(n).collect::<String>() + "…")
            } else {
                value
            }
        }
        (Val::Str(s), "replace") => {
            let t = texts();
            match (t.first(), t.get(1)) {
                (Some(from), Some(to)) => Val::Str(s.replace(from.as_str(), to)),
                _ => value,
            }
        }
        (Val::Str(s), "remove") => {
            let mut out = s.clone();
            for t in texts() {
                out = out.replace(t.as_str(), "");
            }
            Val::Str(out)
        }
        (Val::Str(s), "translate") => {
            let t = texts();
            let (from, to): (Vec<char>, Vec<char>) = (
                t.first().map(|x| x.chars().collect()).unwrap_or_default(),
                t.get(1).map(|x| x.chars().collect()).unwrap_or_default(),
            );
            Val::Str(
                s.chars()
                    .map(|c| {
                        from.iter()
                            .position(|f| *f == c)
                            .and_then(|i| to.get(i).copied())
                            .unwrap_or(c)
                    })
                    .collect(),
            )
        }
        (Val::Str(s), "base64") => Val::Str(base64(s.as_bytes())),
        (Val::Str(s), "languagecode") => lang_lookup(s, |l| l.iso2.to_uppercase()),
        (Val::Str(s), "languageemoji") => lang_lookup(s, |l| l.flag.to_string()),
        (Val::Str(s), "date") => Val::Str(format_date(s, &first())),
        (Val::Num(n), m) => {
            number_modifier(*n, m, &texts()).unwrap_or_else(|| error_marker(&value, name))
        }
        (Val::List(items), m) => {
            list_modifier(items, m, &texts()).unwrap_or_else(|| error_marker(&value, name))
        }
        _ => error_marker(&value, name),
    }
}

pub(super) fn item_condition(
    item: &HashMap<String, Val>,
    field: &str,
) -> Result<(bool, Vec<String>), UnknownField> {
    Ok(match item.get(field) {
        None | Some(Val::Missing) => (false, Vec::new()),
        Some(Val::Str(s)) => (!s.is_empty(), vec![s.to_lowercase()]),
        Some(Val::Bool(b)) => (*b, vec![b.to_string()]),
        Some(Val::Num(n)) => (true, vec![num_text(*n)]),
        Some(Val::List(l)) => (
            !l.is_empty(),
            l.iter().map(|v| v.render().to_lowercase()).collect(),
        ),
        Some(Val::Items(_)) => (false, Vec::new()),
    })
}

pub(super) fn items_modifier(
    items: &[HashMap<String, Val>],
    name: &str,
    args: &[String],
    value: &Val,
    original_name: &str,
    vars: &dyn Fn(&str) -> Val,
) -> Val {
    let first = || args.first().cloned().unwrap_or_default();
    match name {
        "where" => Val::Items(
            items
                .iter()
                .filter(|item| {
                    tracks::evaluate(args, &|f| item_condition(item, f)).unwrap_or(false)
                })
                .cloned()
                .collect(),
        ),
        "pluck" => {
            let field = first().to_lowercase();
            let mut out: Vec<Val> = Vec::new();
            for item in items {
                let found = match item.get(&field) {
                    Some(Val::List(l)) => l.clone(),
                    Some(Val::Missing) | None => Vec::new(),
                    Some(other) => vec![other.clone()],
                };
                for v in found {
                    let text = v.render();
                    if !text.is_empty() && !out.iter().any(|o| o.render() == text) {
                        out.push(Val::Str(text));
                    }
                }
            }
            if out.is_empty() {
                Val::Missing
            } else {
                Val::List(out)
            }
        }
        "each" => each_items(items, &first(), vars),
        "length" => Val::Num(items.len() as f64),
        "exists" => Val::Bool(!items.is_empty()),
        "reverse" => Val::Items(items.iter().rev().cloned().collect()),
        "slice" => {
            let len = items.len() as i64;
            let norm = |n: i64| if n < 0 { (len + n).max(0) } else { n.min(len) } as usize;
            let start = norm(args.first().and_then(|a| a.parse().ok()).unwrap_or(0));
            let end = args
                .get(1)
                .and_then(|a| a.parse().ok())
                .map_or(items.len(), norm);
            Val::Items(
                items
                    .get(start..end.max(start))
                    .unwrap_or_default()
                    .to_vec(),
            )
        }
        _ => error_marker(value, original_name),
    }
}

pub(super) fn each_items(
    items: &[HashMap<String, Val>],
    template: &str,
    outer: &dyn Fn(&str) -> Val,
) -> Val {
    if IN_EACH.with(Cell::get) {
        return Val::Str("{each_cannot_nest}".into());
    }
    let compiled = Template::compile(template);
    IN_EACH.with(|f| f.set(true));
    let mut out: Vec<Val> = Vec::new();
    for item in items {
        let allowed = EACH_BUDGET.with(|b| {
            let left = b.get();
            if left > 0 {
                b.set(left - 1);
            }
            left > 0
        });
        if !allowed {
            break;
        }
        let vars = |name: &str| match name.strip_prefix("track.") {
            Some(field) => item.get(field).cloned().unwrap_or(Val::Missing),
            None => outer(name),
        };
        let (text, _) = render_nodes(&compiled.nodes, &vars);
        if !text.trim().is_empty() {
            out.push(Val::Str(text));
        }
    }
    IN_EACH.with(|f| f.set(false));
    Val::List(out)
}

pub(super) fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub(super) fn format_date(input: &str, pattern: &str) -> String {
    let parts: Vec<&str> = input.split('-').collect();
    let [y, m, d] = parts.as_slice() else {
        return input.to_string();
    };
    let (Ok(yi), Ok(mi), Ok(di)) = (y.parse::<i32>(), m.parse::<usize>(), d.parse::<u32>()) else {
        return input.to_string();
    };
    if !(1..=12).contains(&mi) {
        return input.to_string();
    }
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let weekday = {
        let (mut yy, mut mm) = (yi, mi as i32);
        if mm < 3 {
            mm += 12;
            yy -= 1;
        }
        let k = yy % 100;
        let j = yy / 100;
        let h = (di as i32 + (13 * (mm + 1)) / 5 + k + k / 4 + j / 4 + 5 * j) % 7;
        [
            "Saturday",
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
        ][h as usize]
    };
    let ordinal = match (di % 10, di % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    let month = MONTHS[mi - 1];
    let mut out = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let (unpadded, tok_at) = if chars.get(i + 1) == Some(&'-') {
            (true, i + 2)
        } else {
            (false, i + 1)
        };
        match chars.get(tok_at) {
            Some('Y') => out.push_str(&format!("{yi}")),
            Some('y') => out.push_str(&format!("{:02}", yi % 100)),
            Some('m') => out.push_str(&if unpadded {
                mi.to_string()
            } else {
                format!("{mi:02}")
            }),
            Some('d') => out.push_str(&if unpadded {
                di.to_string()
            } else {
                format!("{di:02}")
            }),
            Some('B') => out.push_str(month),
            Some('b') => out.push_str(&month[..3]),
            Some('o') => out.push_str(&format!("{di}{ordinal}")),
            Some('A') => out.push_str(weekday),
            Some('a') => out.push_str(&weekday[..3]),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(*other);
            }
            None => out.push('%'),
        }
        i = tok_at + 1;
    }
    out
}

pub(super) fn number_modifier(n: f64, name: &str, args: &[String]) -> Option<Val> {
    const B10: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    const B2: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let text = match name {
        "bytes" | "bytes10" => bytes_text(n, 1000.0, &B10, false, false),
        "sbytes" | "sbytes10" => bytes_text(n, 1000.0, &B10, false, true),
        "rbytes" | "rbytes10" => bytes_text(n, 1000.0, &B10, true, false),
        "bytes2" => bytes_text(n, 1024.0, &B2, false, false),
        "sbytes2" => bytes_text(n, 1024.0, &B2, false, true),
        "rbytes2" => bytes_text(n, 1024.0, &B2, true, false),
        "bitrate" => bitrate_text(n, false, false),
        "rbitrate" => bitrate_text(n, true, false),
        "sbitrate" => bitrate_text(n, false, true),
        "time" if args.is_empty() => time_text(n),
        "time" => format_duration(n, &args[0]),
        "star" => "★".repeat(((n / 20.0).round() as usize).min(5)),
        "pstar" => {
            let filled = ((n / 20.0).round() as usize).min(5);
            "★".repeat(filled) + &"☆".repeat(5 - filled)
        }
        "hex" => format!("{:x}", n as i64),
        "octal" => format!("{:o}", n as i64),
        "binary" => format!("{:b}", n as i64),
        _ => return None,
    };
    Some(Val::Str(text))
}

pub(super) fn format_duration(ms: f64, pattern: &str) -> String {
    let total_secs = (ms / 1000.0).floor().max(0.0) as u64;
    let has_hours = pattern.contains("%H") || pattern.contains("%-H");
    let (h, m, s) = if has_hours {
        (total_secs / 3600, (total_secs % 3600) / 60, total_secs % 60)
    } else {
        (0, total_secs / 60, total_secs % 60)
    };
    let mut out = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    let mut group: Option<(String, bool, bool)> = None;
    while i < chars.len() {
        let c = chars[i];
        let target: &mut String = match group.as_mut() {
            Some(g) => &mut g.0,
            None => &mut out,
        };
        match c {
            '[' => {
                group = Some((String::new(), false, false));
            }
            ']' => {
                if let Some((text, had_token, nonzero)) = group.take()
                    && (!had_token || nonzero)
                {
                    out.push_str(&text);
                }
            }
            '%' => {
                let (unpadded, at) = if chars.get(i + 1) == Some(&'-') {
                    (true, i + 2)
                } else {
                    (false, i + 1)
                };
                let tok = chars.get(at).copied();
                let value = match tok {
                    Some('H') => Some(h),
                    Some('M') => Some(m),
                    Some('S') => Some(s),
                    _ => None,
                };
                match (tok, value) {
                    (_, Some(v)) => {
                        let rendered = if unpadded {
                            v.to_string()
                        } else {
                            format!("{v:02}")
                        };
                        let t = match group.as_mut() {
                            Some(g) => {
                                g.1 = true;
                                g.2 |= v != 0;
                                &mut g.0
                            }
                            None => &mut out,
                        };
                        t.push_str(&rendered);
                    }
                    (Some('%'), None) => target.push('%'),
                    (Some('['), None) => target.push('['),
                    (Some(']'), None) => target.push(']'),
                    (Some(other), None) => {
                        target.push('%');
                        target.push(other);
                    }
                    (None, None) => target.push('%'),
                }
                i = at;
            }
            other => target.push(other),
        }
        i += 1;
    }
    out
}

pub(super) fn list_modifier(items: &[Val], name: &str, args: &[String]) -> Option<Val> {
    let eq = |v: &Val, a: &String| v.render().eq_ignore_ascii_case(a);
    Some(match name {
        "join" => Val::Str(
            items
                .iter()
                .map(Val::render)
                .collect::<Vec<_>>()
                .join(args.first().map_or(", ", String::as_str)),
        ),
        "length" => Val::Num(items.len() as f64),
        "first" => items.first().cloned().unwrap_or(Val::Missing),
        "last" => items.last().cloned().unwrap_or(Val::Missing),
        "reverse" => Val::List(items.iter().rev().cloned().collect()),
        "unique" => {
            let mut out: Vec<Val> = Vec::new();
            for v in items {
                if !out
                    .iter()
                    .any(|o| o.render().eq_ignore_ascii_case(&v.render()))
                {
                    out.push(v.clone());
                }
            }
            Val::List(out)
        }
        "keep" => Val::List(
            items
                .iter()
                .filter(|v| args.iter().any(|a| eq(v, a)))
                .cloned()
                .collect(),
        ),
        "remove" => Val::List(
            items
                .iter()
                .filter(|v| !args.iter().any(|a| eq(v, a)))
                .cloned()
                .collect(),
        ),
        "replace" => {
            let (from, to) = (args.first()?, args.get(1)?);
            Val::List(
                items
                    .iter()
                    .map(|v| {
                        if eq(v, from) {
                            Val::Str(to.clone())
                        } else {
                            v.clone()
                        }
                    })
                    .collect(),
            )
        }
        "slice" => {
            let len = items.len() as i64;
            let norm = |n: i64| if n < 0 { (len + n).max(0) } else { n.min(len) } as usize;
            let start = norm(args.first()?.parse().ok()?);
            let end = args
                .get(1)
                .and_then(|a| a.parse().ok())
                .map_or(items.len(), norm);
            Val::List(items.get(start..end.max(start))?.to_vec())
        }
        "sort" | "rsort" | "lsort" => {
            let mut out = items.to_vec();
            let numeric = items.iter().all(|v| matches!(v, Val::Num(_)));
            out.sort_by(|a, b| match (a, b) {
                (Val::Num(x), Val::Num(y)) if numeric => {
                    x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal)
                }
                _ if name == "lsort" => a.render().cmp(&b.render()),
                _ => a.render().to_lowercase().cmp(&b.render().to_lowercase()),
            });
            if name == "rsort" {
                out.reverse();
            }
            Val::List(out)
        }
        "languagecode" => Val::List(
            items
                .iter()
                .map(|v| lang_lookup(&v.render(), |l| l.iso2.to_uppercase()))
                .collect(),
        ),
        "languageemoji" => Val::List(
            items
                .iter()
                .map(|v| lang_lookup(&v.render(), |l| l.flag.to_string()))
                .collect(),
        ),
        _ => return None,
    })
}
