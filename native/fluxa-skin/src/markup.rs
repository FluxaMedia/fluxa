use serde_json::{Map, Value, json};

use crate::contract::contract;
use crate::layout::Node;

const TEXT_TAGS: [&str; 13] = [
    "h1", "h2", "h3", "h4", "h5", "h6", "p", "span", "small", "label", "strong", "em", "code",
];
const ROW_TAGS: [&str; 3] = ["a", "button", "li"];
const COLUMN_TAGS: [&str; 11] = [
    "div", "section", "article", "aside", "header", "footer", "main", "nav", "ul", "form", "figure",
];
const NODE_FIELDS: [&str; 11] = [
    "src", "style", "class", "i18n", "width", "height", "grow", "fill", "gap", "padding", "align",
];

pub(crate) fn is_markup(file: &str) -> bool {
    file.ends_with(".html")
}

pub(crate) fn parse(source: &str) -> Result<Node, String> {
    parse_from(source, 1)
}

pub(crate) fn parse_from(source: &str, first: usize) -> Result<Node, String> {
    let mut reader = Reader {
        source,
        at: 0,
        first,
    };
    let root = reader
        .element()?
        .ok_or_else(|| format!("line {first}: needs one element"))?;
    reader.blank()?;
    if reader.at < source.len() {
        return Err(reader.fail("only one outer element is allowed; wrap them in <column>"));
    }
    serde_json::from_value(root).map_err(|error| error.to_string())
}

pub(crate) fn end_of_block(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut quote = None;
    let mut tag = false;
    let mut chars = text[open..].char_indices();
    while let Some((at, c)) = chars.next() {
        if quote.is_none() && !tag && text[open + at..].starts_with("<!--") {
            let skipped = text[open + at..].find("-->")? + 2;
            while chars.next().is_some_and(|(next, _)| next < at + skipped) {}
            continue;
        }
        match (quote, c) {
            (Some(held), c) if c == held => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') if tag => quote = Some(c),
            (None, '<') => tag = true,
            (None, '>') => tag = false,
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + at);
                }
            }
            _ => {}
        }
    }
    None
}

struct Reader<'a> {
    source: &'a str,
    at: usize,
    first: usize,
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.source[self.at..]
    }

    fn fail(&self, message: impl std::fmt::Display) -> String {
        let line = self.source[..self.at].matches('\n').count() + self.first;
        format!("line {line}: {message}")
    }

    fn blank(&mut self) -> Result<(), String> {
        loop {
            let rest = self.rest();
            self.at += rest.len() - rest.trim_start().len();
            if !self.rest().starts_with("<!--") {
                return Ok(());
            }
            let end = self
                .rest()
                .find("-->")
                .ok_or_else(|| self.fail("comment is never closed"))?;
            self.at += end + 3;
        }
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    fn name(&mut self) -> &'a str {
        let rest = self.rest();
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.')))
            .unwrap_or(rest.len());
        self.at += end;
        &rest[..end]
    }

    fn attributes(&mut self, tag: &str) -> Result<Vec<(String, Option<String>)>, String> {
        let mut found: Vec<(String, Option<String>)> = Vec::new();
        loop {
            let rest = self.rest();
            self.at += rest.len() - rest.trim_start().len();
            if self.rest().starts_with('>') || self.rest().starts_with("/>") {
                return Ok(found);
            }
            let name = self.name().to_owned();
            if name.is_empty() {
                return Err(self.fail(format!("<{tag}> is never closed with >")));
            }
            if found.iter().any(|(known, _)| *known == name) {
                return Err(self.fail(format!("{name} is written twice on <{tag}>")));
            }
            let value = if self.eat("=") {
                let quote = ['"', '\'']
                    .into_iter()
                    .find(|quote| self.rest().starts_with(*quote))
                    .ok_or_else(|| self.fail(format!("{name}= needs a value in quotes")))?;
                let inner = &self.rest()[1..];
                let end = inner
                    .find(quote)
                    .ok_or_else(|| self.fail(format!("{name}= is missing its closing quote")))?;
                self.at += end + 2;
                Some(plain(&inner[..end]))
            } else {
                None
            };
            found.push((name, value));
        }
    }

    fn element(&mut self) -> Result<Option<Value>, String> {
        self.blank()?;
        if self.rest().starts_with("</") || !self.eat("<") {
            return Ok(None);
        }
        let opened = self.at;
        let tag = self.name();
        if tag.is_empty() {
            return Err(self.fail("< needs an element name"));
        }
        let attributes = self.attributes(tag)?;
        let mut children = Vec::new();
        let mut text = String::new();
        if !self.eat("/>") {
            self.eat(">");
            loop {
                let end = self.rest().find('<').ok_or_else(|| {
                    self.at = opened;
                    self.fail(format!("<{tag}> is never closed"))
                })?;
                let words = self.rest()[..end].split_whitespace().collect::<Vec<_>>();
                if !words.is_empty() {
                    if !text.is_empty() {
                        return Err(self.fail("put text next to other elements in <span>"));
                    }
                    text = plain(&words.join(" "));
                }
                self.at += end;
                if self.eat("</") {
                    let closing = self.name();
                    if closing != tag {
                        return Err(self.fail(format!("</{closing}> closes <{tag}>")));
                    }
                    self.at += self.rest().find('>').map_or(0, |end| end + 1);
                    break;
                }
                if self.rest().starts_with("<!--") {
                    self.blank()?;
                } else if let Some(child) = self.element()? {
                    children.push(child);
                }
            }
        }
        let resume = std::mem::replace(&mut self.at, opened);
        let built = build(tag, attributes, text, children).map_err(|error| self.fail(error))?;
        self.at = resume;
        Ok(Some(built))
    }
}

fn plain(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

fn literal(value: &str) -> Value {
    match value {
        "true" => json!(true),
        "false" => json!(false),
        _ => value
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite())
            .map_or_else(|| json!(value), |number| json!(number)),
    }
}

fn build(
    tag: &str,
    attributes: Vec<(String, Option<String>)>,
    text: String,
    mut children: Vec<Value>,
) -> Result<Value, String> {
    let spec = contract();
    let mut node = Map::new();
    let mut extra = Map::new();
    let mut each = Map::new();
    let kind =
        if spec.primitives.iter().any(|known| known == tag) || spec.components.contains_key(tag) {
            Some(tag)
        } else {
            let kind = [
                (&TEXT_TAGS[..], "text"),
                (&ROW_TAGS[..], "row"),
                (&COLUMN_TAGS[..], "column"),
            ]
            .into_iter()
            .find(|(tags, _)| tags.contains(&tag))
            .map(|(_, kind)| kind);
            if kind.is_some() {
                node.insert("tag".to_owned(), json!(tag));
            }
            kind
        };
    if let Some(kind) = kind {
        node.insert("type".to_owned(), json!(kind));
    } else {
        node.insert("include".to_owned(), json!(tag.replace('-', "_")));
    }
    for (name, value) in attributes {
        let flag = value.is_none();
        let value = value.unwrap_or_default();
        match name.as_str() {
            "if" => {
                node.insert("when".to_owned(), json!(value));
            }
            "each" | "as" => {
                each.insert(name, json!(value));
            }
            "limit" => {
                each.insert(name, literal(&value));
            }
            "type" if node.contains_key("tag") => {
                node.insert("type".to_owned(), json!(value));
            }
            "action" => {
                node.insert(name, crate::blocks::action(&value)?);
            }
            "justify" => {
                node.insert(name, json!(value));
            }
            field if NODE_FIELDS.contains(&field) => {
                let value = match field {
                    "fill" if flag => json!(true),
                    "width" | "height" | "grow" | "fill" | "gap" | "padding" => literal(&value),
                    _ => json!(value),
                };
                node.insert(name, value);
            }
            _ if kind.is_none() => {
                extra.insert(name, json!(value));
            }
            _ => {
                extra.insert(name, if flag { json!(true) } else { literal(&value) });
            }
        }
    }
    if !text.is_empty() {
        match node.get("type").and_then(Value::as_str) {
            Some("text") => {
                node.insert("text".to_owned(), json!(text));
            }
            Some(_) => children.insert(0, json!({"type": "text", "tag": "span", "text": text})),
            None => return Err(format!("<{tag}> takes no text")),
        }
    }
    if !children.is_empty() {
        if kind.is_none() {
            return Err(format!("<{tag}> takes no elements inside"));
        }
        node.insert("children".to_owned(), Value::Array(children));
    }
    if !extra.is_empty() {
        let field = if kind.is_some() { "props" } else { "with" };
        node.insert(field.to_owned(), Value::Object(extra));
    }
    if each.is_empty() {
        return Ok(Value::Object(node));
    }
    if !each.contains_key("each") {
        return Err("as and limit need each".to_owned());
    }
    each.entry("as").or_insert_with(|| json!("item"));
    each.insert("template".to_owned(), Value::Object(node));
    Ok(Value::Object(each))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_builds_the_same_node_as_json() {
        let node = parse(
            r#"
            <!-- a card -->
            <column class="poster" action="open_detail(id: card.id, type: card.itemType)">
              <image src="{card.artworkUrl}" if="card.artworkUrl" fit="cover"/>
              <h4 lines="1">{card.title}</h4>
              <button action="play(id: card.id)">Don't wait &amp; play</button>
              <title-logo each="card.logos" as="logo" title="card.title"/>
            </column>"#,
        )
        .unwrap();
        let json: Node = serde_json::from_value(json!({
            "type": "column",
            "class": "poster",
            "action": {"name": "open_detail", "args": {"id": "{card.id}", "type": "{card.itemType}"}},
            "children": [
                {"type": "image", "src": "{card.artworkUrl}", "when": "card.artworkUrl", "props": {"fit": "cover"}},
                {"type": "text", "tag": "h4", "text": "{card.title}", "props": {"lines": 1.0}},
                {"type": "row", "tag": "button", "action": {"name": "play", "args": {"id": "{card.id}"}},
                 "children": [{"type": "text", "tag": "span", "text": "Don't wait & play"}]},
                {"each": "card.logos", "as": "logo",
                 "template": {"include": "title_logo", "with": {"title": "card.title"}}},
            ],
        }))
        .unwrap();
        assert_eq!(format!("{node:?}"), format!("{json:?}"));
    }

    #[test]
    fn mistakes_name_their_line() {
        assert_eq!(
            parse("<column>\n  <text>a</row>\n</column>").unwrap_err(),
            "line 2: </row> closes <text>"
        );
        assert_eq!(
            parse("<column>\n  <row>\n</column>").unwrap_err(),
            "line 3: </column> closes <row>"
        );
        assert_eq!(
            parse("<row/>\n<row/>").unwrap_err(),
            "line 2: only one outer element is allowed; wrap them in <column>"
        );
    }

    #[test]
    fn a_block_ends_at_its_own_brace() {
        let css = "@layout card { <text class=\"}\">it's {card.title}</text> } .a { gap: 1px; }";
        let end = end_of_block(css, 13).unwrap();
        assert_eq!(&css[end..], "} .a { gap: 1px; }");
    }
}
