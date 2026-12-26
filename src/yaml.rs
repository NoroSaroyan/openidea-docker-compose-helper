//! A bounded projection of the YAML event stream, with editor coordinates.
use openidea_plugin::{Position, Range};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use yaml_rust2::{
    parser::{Event, Parser},
    scanner::{Marker, TScalarStyle},
};

pub const MAX_BYTES: usize = 192 * 1024;
const MAX_WEIGHT: usize = 1024 * 1024;

#[derive(Debug, PartialEq)]
pub enum Error {
    Invalid(u32),
    Limit,
    Multiple,
    NoServices,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub range: Range,
    /// Editing this value could also change an alias elsewhere in the document.
    pub anchored: bool,
    value: Rc<Value>,
}

#[derive(Debug)]
enum Value {
    Text(String),
    List(Vec<Node>),
    Map(Vec<(Node, Node)>),
}

impl Node {
    pub fn is_map(&self) -> bool {
        matches!(self.value.as_ref(), Value::Map(_))
    }

    pub fn text(&self) -> Option<&str> {
        match self.value.as_ref() {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn items(&self) -> &[Node] {
        match self.value.as_ref() {
            Value::List(items) => items,
            _ => &[],
        }
    }

    pub fn entries(&self) -> &[(Node, Node)] {
        match self.value.as_ref() {
            Value::Map(map) => map,
            _ => &[],
        }
    }

    pub fn get(&self, name: &str) -> Option<&Node> {
        self.entries()
            .iter()
            .find(|(k, _)| k.text() == Some(name))
            .map(|(_, v)| v)
    }

    pub fn field(&self, name: &str) -> Option<&str> {
        self.get(name)?.text()
    }
}

struct Reader<'a> {
    parser: Parser<std::str::Chars<'a>>,
    bom: bool,
    // yaml-rust2 counts Unicode scalars, OpenIDEA counts UTF-16 code units.
    wide: Vec<Position>,
    widths: Vec<u32>,
    anchors: BTreeMap<usize, (Node, usize)>,
    used: usize,
}

fn line(mark: Marker) -> u32 {
    mark.line().saturating_sub(1) as u32
}

pub fn parse(input: &str) -> Result<Node, Error> {
    if input.len() > MAX_BYTES {
        return Err(Error::Limit);
    }
    let mut wide = vec![];
    let mut widths = vec![];
    for (row, s) in input.split('\n').enumerate() {
        let mut width = 0;
        for (i, c) in s.trim_end_matches('\r').chars().enumerate() {
            if c.len_utf16() == 2 {
                wide.push(Position::new(row as u32, i as u32));
            }
            width += c.len_utf16() as u32;
        }
        widths.push(width);
    }
    let mut r = Reader {
        parser: Parser::new_from_str(input.strip_prefix('\u{feff}').unwrap_or(input)),
        bom: input.starts_with('\u{feff}'),
        wide,
        widths,
        anchors: BTreeMap::new(),
        used: 0,
    };
    r.next()?; // StreamStart
    if r.next()?.0 != Event::DocumentStart {
        return Err(Error::Invalid(0));
    }
    let node = r.node(0, false)?;
    if r.next()?.0 != Event::DocumentEnd || r.next()?.0 != Event::StreamEnd {
        return Err(Error::Multiple);
    }
    Ok(node)
}

impl Reader<'_> {
    fn next(&mut self) -> Result<(Event, Marker), Error> {
        self.parser
            .next_token()
            .map_err(|e| Error::Invalid(line(*e.marker())))
    }

    fn until(&mut self, end: Event) -> Result<bool, Error> {
        let (event, _) = self
            .parser
            .peek()
            .map_err(|e| Error::Invalid(line(*e.marker())))?;
        if event != &end {
            return Ok(true);
        }
        self.next()?;
        Ok(false)
    }

    fn range(&self, mark: Marker, skip: u32, len: u32) -> Range {
        let row = line(mark);
        let col = mark.col() as u32 + u32::from(row == 0 && self.bom);
        let extra = self.wide.partition_point(|p| *p < Position::new(row, col))
            - self.wide.partition_point(|p| p.line < row);
        let width = self.widths.get(row as usize).copied().unwrap_or_default();
        let start = (col + extra as u32 + skip).min(width);
        Range::new(
            Position::new(row, start),
            Position::new(row, (start + len).min(width)),
        )
    }

    fn charge(&mut self, weight: usize) -> Result<(), Error> {
        self.used += weight;
        if self.used > MAX_WEIGHT {
            Err(Error::Limit)
        } else {
            Ok(())
        }
    }

    fn node(&mut self, depth: usize, anchored: bool) -> Result<Node, Error> {
        if depth > 40 {
            return Err(Error::Limit);
        }
        let before = self.used;
        self.charge(80)?;
        let (event, mark) = self.next()?;
        let mut range = self.range(mark, 0, 1);
        let (value, anchor, tag) = match event {
            Event::Alias(id) => {
                let (node, weight) = self
                    .anchors
                    .get(&id)
                    .cloned()
                    .ok_or(Error::Invalid(line(mark)))?;
                // Charge the expanded cost even when the underlying storage is shared.
                self.charge(weight)?;
                return Ok(Node { range, ..node });
            }
            Event::Scalar(s, style, id, tag) => {
                self.charge(s.len())?;
                let quoted = matches!(
                    style,
                    TScalarStyle::SingleQuoted | TScalarStyle::DoubleQuoted
                );
                range = self.range(mark, quoted as u32, s.encode_utf16().count() as u32);
                (Value::Text(s), id, tag)
            }
            Event::SequenceStart(id, tag) => {
                let mut values = vec![];
                while self.until(Event::SequenceEnd)? {
                    values.push(self.node(depth + 1, anchored || id != 0)?);
                }
                (Value::List(values), id, tag)
            }
            Event::MappingStart(id, tag) => {
                let mut entries = vec![];
                let mut keys = BTreeSet::new();
                let mut merge = None;
                while self.until(Event::MappingEnd)? {
                    let key = self.node(depth + 1, anchored || id != 0)?;
                    let name = key.text().ok_or(Error::Invalid(key.range.start.line))?;
                    if !keys.insert(name.to_owned()) {
                        return Err(Error::Invalid(key.range.start.line));
                    }
                    let val = self.node(depth + 1, anchored || id != 0)?;
                    if name == "<<" {
                        merge = Some(val);
                    } else {
                        entries.push((key, val));
                    }
                }
                // Explicit values win, then the first mapping in a merge sequence.
                if let Some(m) = merge {
                    for map in std::iter::once(&m).chain(m.items()) {
                        for (k, v) in map.entries() {
                            if keys.insert(k.text().unwrap_or_default().to_owned()) {
                                entries.push((k.clone(), v.clone()));
                            }
                        }
                    }
                }
                (Value::Map(entries), id, tag)
            }
            _ => return Err(Error::Invalid(line(mark))),
        };
        let value = if tag.is_some_and(|t| t.handle == "!" && t.suffix == "reset") {
            Value::Text(String::new())
        } else {
            value
        };
        let node = Node {
            range,
            anchored: anchored || anchor != 0,
            value: Rc::new(value),
        };
        if anchor != 0 {
            self.anchors
                .insert(anchor, (node.clone(), self.used - before));
        }
        Ok(node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_cover_unquoted_contents_in_utf16() {
        let doc = parse("name: stack\r\nlist: ['🐳', \"db\", api]\r\n").unwrap();
        let values = doc.get("list").unwrap().items();
        for (n, start, end) in [(0, 8, 10), (1, 14, 16), (2, 19, 22)] {
            assert_eq!(
                values[n].range,
                Range::new(Position::new(1, start), Position::new(1, end))
            );
        }
    }

    #[test]
    fn merge_precedence_and_source_positions() {
        let doc = parse("x: &x {a: one, b: from-x}\ny: &y {a: two, c: from-y}\nz:\n  <<: [*x, *y]\n  b: local\n  seq: !reset [3]\n").unwrap();
        let z = doc.get("z").unwrap();
        assert_eq!(z.field("a"), Some("one"));
        assert_eq!(z.field("b"), Some("local"));
        assert_eq!(z.field("c"), Some("from-y"));
        assert_eq!(z.get("a").unwrap().range.start.line, 0);
        assert!(z.get("seq").unwrap().items().is_empty());
    }

    #[test]
    fn invalid_or_ambiguous_documents_do_not_return_partial_trees() {
        for bad in [
            "",
            "a: [b\n",
            "a: *missing",
            "a: 1\na: 2",
            "&a [*a]",
            "a:\n x: 1\n  y: 1",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(parse("---\na: 1\n---\nb: 2").unwrap_err(), Error::Multiple);
    }

    #[test]
    fn enforces_size_depth_and_alias_work_limits() {
        assert_eq!(parse(&"a".repeat(MAX_BYTES + 1)).unwrap_err(), Error::Limit);
        assert_eq!(
            parse(&format!("{}{}", "[".repeat(60), "]".repeat(60))).unwrap_err(),
            Error::Limit
        );
        let mut input = "top: &a0 [a, b, c]\n".to_string();
        for n in 1..16 {
            input.push_str(&format!(
                "l{n}: &a{n} [{}]\n",
                format!("*a{}, ", n - 1).repeat(5)
            ));
        }
        assert_eq!(parse(&input).unwrap_err(), Error::Limit);
    }
}
