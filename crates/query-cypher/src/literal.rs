//! Provisional (#988): Cypher `CREATE` patterns read as a graph literal. A translator, not a write: nothing runs against a
//! store. It reads the syntax tree of decypher (so every refusal has its position in the text) and takes `CREATE` clauses of
//! node and relationship patterns whose property values are literals; every other clause or expression is refused by name.
//!
//! Mapping: a node's id is its `id` property, else its variable, else a generated `n1`, `n2`, … (in the order of the text);
//! the first label is its kind (`node` without a label), its `label` (else `name`) property its label, the other properties
//! its payload (further labels as the payload key `labels`). A relationship's type is the kind of the edge, its `label`
//! property its label, its `id` property its id (else `source>target`, `source>target#2`, … for parallel edges). A
//! relationship of the containment type (default `CONTAINS`) is not an edge but the `parent` of the member.
use arqlet_query::Value;
use decypher::syntax::{SyntaxKind as K, SyntaxNode};
use std::collections::{BTreeMap, BTreeSet};

/// A refusal: what is wrong and the byte offset in the text where it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiteralError {
    pub message: String,
    pub offset: usize,
}

/// A node of the literal. `props` is the payload (without `id` and the property used as the label).
#[derive(Clone, Debug, PartialEq)]
pub struct LiteralNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub parent: Option<String>,
    pub props: BTreeMap<String, Value>,
}

/// An edge of the literal; `label` is the text of the edge's `label` property.
#[derive(Clone, Debug, PartialEq)]
pub struct LiteralEdge {
    pub id: String,
    pub kind: String,
    pub source: String,
    pub target: String,
    pub label: Option<String>,
    pub props: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct GraphLiteral {
    pub nodes: Vec<LiteralNode>,
    pub edges: Vec<LiteralEdge>,
}

type Res<T> = Result<T, LiteralError>;

fn refuse<T>(at: &SyntaxNode, message: impl Into<String>) -> Res<T> {
    at_offset(offset(at), message)
}

fn at_offset<T>(offset: usize, message: impl Into<String>) -> Res<T> {
    Err(LiteralError {
        message: message.into(),
        offset,
    })
}

fn offset(n: &SyntaxNode) -> usize {
    usize::from(n.text_range().start())
}

fn text(n: &SyntaxNode) -> String {
    n.text().to_string().trim().to_string()
}

/// Reads the `CREATE` patterns of `query` as a graph. `containment` is the relationship type that means "contains".
pub fn graph_literal(query: &str, containment: &str) -> Result<GraphLiteral, LiteralError> {
    if query.len() > crate::MAX_QUERY_BYTES {
        return at_offset(
            0,
            format!(
                "the text is {} bytes; the limit is {}",
                query.len(),
                crate::MAX_QUERY_BYTES
            ),
        );
    }
    let parsed = decypher::parse_cst(query);
    if let Some(e) = parsed.errors.first() {
        return at_offset(e.span().start, format!("syntax: {e}"));
    }
    let mut reader = Reader {
        containment,
        ..Reader::default()
    };
    let mut creates = 0;
    for statement in parsed
        .tree
        .descendants()
        .filter(|n| n.kind() == K::STATEMENT)
    {
        for clause in statement.children() {
            if clause.kind() != K::CREATE_CLAUSE {
                let word = clause
                    .first_token()
                    .map_or(String::new(), |t| t.text().to_uppercase());
                return refuse(
                    &clause,
                    format!("{word} is not part of a graph literal: only CREATE patterns are read (nothing is run, and Cypher writes are not translated)"),
                );
            }
            creates += 1;
            for element in clause
                .descendants()
                .filter(|n| n.kind() == K::PATTERN_ELEMENT)
            {
                reader.element(&element)?;
            }
            if let Some(path) = clause.descendants().find(|n| {
                n.kind() == K::PATTERN_PART && n.children().any(|c| c.kind() == K::VARIABLE)
            }) {
                return refuse(&path, "a path variable is not part of a graph literal");
            }
        }
    }
    if creates == 0 {
        return at_offset(
            0,
            "a graph literal needs a CREATE clause with node patterns",
        );
    }
    Ok(reader.out)
}

/// A node as the text gave it first: what a later mention must agree with.
struct Given {
    labels: Vec<String>,
    props: BTreeMap<String, Value>,
}

#[derive(Default)]
struct Reader<'a> {
    containment: &'a str,
    out: GraphLiteral,
    index: BTreeMap<String, usize>,
    /// What each node was given first (`None` while it was only mentioned bare).
    given: Vec<Option<Given>>,
    variables: BTreeMap<String, String>,
    generated: BTreeSet<String>,
    edge_ids: BTreeSet<String>,
    parallel: BTreeMap<String, usize>,
}

impl Reader<'_> {
    fn element(&mut self, element: &SyntaxNode) -> Res<()> {
        let mut nodes = element.children().filter(|c| c.kind() == K::NODE_PATTERN);
        let Some(first) = nodes.next() else {
            return refuse(element, "a pattern needs node patterns in parentheses");
        };
        let mut left = self.node(&first)?;
        for link in element
            .children()
            .filter(|c| c.kind() == K::PATTERN_ELEMENT_CHAIN)
        {
            let rel = link
                .children()
                .find(|c| c.kind() == K::RELATIONSHIP_PATTERN);
            let right = link.children().find(|c| c.kind() == K::NODE_PATTERN);
            let (Some(rel), Some(right)) = (rel, right) else {
                return refuse(
                    &link,
                    "a pattern is nodes joined by relationships (`(a)-[:T]->(b)`)",
                );
            };
            let right = self.node(&right)?;
            self.relationship(&rel, &left, &right)?;
            left = right;
        }
        Ok(())
    }

    /// The id of the node a node pattern stands for; the node is made when it is new.
    fn node(&mut self, pattern: &SyntaxNode) -> Res<String> {
        let variable = pattern
            .children()
            .find(|c| c.kind() == K::VARIABLE)
            .map(|v| name(&v));
        let labels: Vec<String> = pattern
            .descendants()
            .filter(|n| n.kind() == K::NODE_LABEL)
            .map(|l| name(&l))
            .collect();
        let mut props = properties(pattern)?;
        let explicit = match props.remove("id") {
            None => None,
            Some((Value::String(s), _)) => Some(s),
            Some((Value::Int(i), _)) => Some(i.to_string()),
            Some((_, at)) => return at_offset(at, "the id of a node is a string or an integer"),
        };
        let id = match (&explicit, &variable) {
            (Some(id), Some(v)) => match self.variables.get(v) {
                Some(known) if known != id => {
                    return refuse(
                        pattern,
                        format!("variable `{v}` stands for node `{known}`, not `{id}`"),
                    )
                }
                _ => id.clone(),
            },
            (Some(id), None) => id.clone(),
            (None, Some(v)) => self.variables.get(v).cloned().unwrap_or_else(|| v.clone()),
            (None, None) => {
                let mut k = self.generated.len() + 1;
                while self.index.contains_key(&format!("n{k}")) {
                    k += 1;
                }
                format!("n{k}")
            }
        };
        if self.generated.contains(&id) && (explicit.is_some() || variable.is_some()) {
            return refuse(
                pattern,
                format!("the id `{id}` is also the generated id of an earlier node without an id"),
            );
        }
        let props: BTreeMap<String, Value> = props.into_iter().map(|(k, (v, _))| (k, v)).collect();
        let bare = labels.is_empty() && props.is_empty() && explicit.is_none();
        match self.index.get(&id).copied() {
            Some(at) => match &self.given[at] {
                Some(g)
                    if !bare
                        && (g.labels != labels && !labels.is_empty()
                            || g.props != props && !props.is_empty()) =>
                {
                    return refuse(
                        pattern,
                        format!("node `{id}` is given twice with different labels or properties"),
                    )
                }
                Some(_) => {}
                None if !bare => {
                    self.fill(at, &labels, &props, pattern)?;
                    self.given[at] = Some(Given { labels, props });
                }
                None => {}
            },
            None => {
                if explicit.is_none() && variable.is_none() {
                    self.generated.insert(id.clone());
                }
                self.index.insert(id.clone(), self.out.nodes.len());
                self.out.nodes.push(LiteralNode {
                    id: id.clone(),
                    kind: "node".into(),
                    label: id.clone(),
                    parent: None,
                    props: BTreeMap::new(),
                });
                self.given.push(None);
                if !bare {
                    let at = self.out.nodes.len() - 1;
                    self.fill(at, &labels, &props, pattern)?;
                    self.given[at] = Some(Given { labels, props });
                }
            }
        }
        if let Some(v) = variable {
            self.variables.insert(v, id.clone());
        }
        Ok(id)
    }

    /// Writes kind, label and payload of node `at` from what the pattern gave.
    fn fill(
        &mut self,
        at: usize,
        labels: &[String],
        props: &BTreeMap<String, Value>,
        pattern: &SyntaxNode,
    ) -> Res<()> {
        let mut props = props.clone();
        let label = ["label", "name"]
            .into_iter()
            .find_map(|k| match props.get(k) {
                Some(Value::String(s)) => Some((k, s.clone())),
                _ => None,
            });
        if let Some((key, _)) = &label {
            props.remove(*key);
        }
        if labels.len() > 1 {
            if props.contains_key("labels") {
                return refuse(
                    pattern,
                    "the property `labels` is reserved for the labels after the first",
                );
            }
            props.insert(
                "labels".into(),
                Value::List(labels.iter().cloned().map(Value::String).collect()),
            );
        }
        let node = &mut self.out.nodes[at];
        if let Some(first) = labels.first() {
            node.kind = first.clone();
        }
        if let Some((_, label)) = label {
            node.label = label;
        }
        node.props = props;
        Ok(())
    }

    fn relationship(&mut self, rel: &SyntaxNode, left: &str, right: &str) -> Res<()> {
        let arrows: String = rel
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .map(|t| t.text().to_string())
            .collect();
        let (source, target) = match (arrows.contains('<'), arrows.contains('>')) {
            (false, true) => (left, right),
            (true, false) => (right, left),
            (true, true) => return refuse(rel, "a relationship points one way (`->` or `<-`), not both"),
            (false, false) => return refuse(rel, "a relationship needs a direction (`->` or `<-`): the edge of a graph literal has one"),
        };
        let detail = rel.children().find(|c| c.kind() == K::RELATIONSHIP_DETAIL);
        let Some(detail) = detail else {
            return refuse(rel, "a relationship needs a type (`-[:TYPE]->`)");
        };
        if detail.children_with_tokens().any(|e| e.kind() == K::STAR)
            || detail.children().any(|c| c.kind() == K::RANGE_LITERAL)
        {
            return refuse(
                rel,
                "a variable-length relationship (`*`) is not part of a graph literal",
            );
        }
        let types: Vec<String> = detail
            .descendants()
            .filter(|n| n.kind() == K::REL_TYPE_NAME)
            .map(|n| name(&n))
            .collect();
        let [kind] = types.as_slice() else {
            return refuse(rel, "a relationship needs exactly one type (`-[:TYPE]->`)");
        };
        let mut props = properties(&detail)?;
        if kind == self.containment {
            if !props.is_empty() {
                return refuse(
                    rel,
                    format!("the containment relationship `{kind}` has no properties"),
                );
            }
            return self.contain(rel, source, target);
        }
        let take = |props: &mut BTreeMap<String, (Value, usize)>, key: &str| props.remove(key);
        let explicit = match take(&mut props, "id") {
            None => None,
            Some((Value::String(s), _)) => Some(s),
            Some((Value::Int(i), _)) => Some(i.to_string()),
            Some((_, at)) => return at_offset(at, "the id of an edge is a string or an integer"),
        };
        let label = match props.get("label") {
            Some((Value::String(s), _)) => {
                let s = s.clone();
                props.remove("label");
                Some(s)
            }
            _ => None,
        };
        let id = match explicit {
            Some(id) => id,
            None => {
                let base = format!("{source}>{target}");
                loop {
                    let n = self.parallel.entry(base.clone()).or_insert(0);
                    *n += 1;
                    let id = if *n == 1 {
                        base.clone()
                    } else {
                        format!("{base}#{n}")
                    };
                    if !self.edge_ids.contains(&id) {
                        break id;
                    }
                }
            }
        };
        if !self.edge_ids.insert(id.clone()) {
            return refuse(rel, format!("the edge id `{id}` is used twice"));
        }
        self.out.edges.push(LiteralEdge {
            id,
            kind: kind.clone(),
            source: source.into(),
            target: target.into(),
            label,
            props: props.into_iter().map(|(k, (v, _))| (k, v)).collect(),
        });
        Ok(())
    }

    /// `container -[:CONTAINS]-> member`: one container for a member, and no cycle.
    fn contain(&mut self, rel: &SyntaxNode, container: &str, member: &str) -> Res<()> {
        let parent_of = |r: &Self, id: &str| r.out.nodes[r.index[id]].parent.clone();
        match parent_of(self, member) {
            Some(p) if p == container => return Ok(()),
            Some(p) => {
                return refuse(rel, format!("node `{member}` has two containers, `{p}` and `{container}`: a node is in one container"))
            }
            None => {}
        }
        let mut chain = vec![container.to_string()];
        while chain.last().is_some_and(|c| c != member) {
            match parent_of(self, chain.last().unwrap()) {
                Some(p) => chain.push(p),
                None => break,
            }
        }
        if chain.last().is_some_and(|c| c == member) {
            let names: Vec<String> = chain.iter().map(|c| format!("`{c}`")).collect();
            return refuse(
                rel,
                format!(
                    "containment cycle: {} (and `{member}` would be in `{container}`)",
                    names.join(" in ")
                ),
            );
        }
        let at = self.index[member];
        self.out.nodes[at].parent = Some(container.to_string());
        Ok(())
    }
}

/// The text of a name node (a variable, label or type), without the backticks of an escaped name.
fn name(n: &SyntaxNode) -> String {
    let t = text(n);
    match t.strip_prefix('`').and_then(|s| s.strip_suffix('`')) {
        Some(inner) => inner.replace("``", "`"),
        None => t,
    }
}

/// The key and the one value node of an entry of a map literal; an expression that decypher leaves as several elements is refused.
fn entry(entry: &SyntaxNode) -> Res<(String, SyntaxNode)> {
    let key = entry
        .children()
        .find(|c| c.kind() == K::PROPERTY_KEY_NAME)
        .map(|k| name(&k))
        .unwrap_or_default();
    let rest: Vec<_> = entry
        .children_with_tokens()
        .filter(|e| {
            !matches!(
                e.kind(),
                K::PROPERTY_KEY_NAME | K::COLON | K::WHITESPACE | K::COMMENT
            )
        })
        .collect();
    match rest.as_slice() {
        [one] if one.as_node().is_some() => Ok((key, one.as_node().unwrap().clone())),
        _ => {
            let from = rest
                .first()
                .map_or(offset(entry), |e| usize::from(e.text_range().start()));
            let to = usize::from(entry.text_range().end());
            let shown = entry.text().to_string();
            let shown = shown
                .get(from - offset(entry)..to - offset(entry))
                .unwrap_or_default()
                .trim()
                .to_string();
            at_offset(from, format!("a property value must be a literal (string, number, boolean, null, list or map of these), not `{shown}`"))
        }
    }
}

/// The literal properties of a node or relationship pattern, each with the offset of its value.
fn properties(pattern: &SyntaxNode) -> Res<BTreeMap<String, (Value, usize)>> {
    let mut out = BTreeMap::new();
    let Some(holder) = pattern.children().find(|c| c.kind() == K::PROPERTIES) else {
        return Ok(out);
    };
    let Some(map) = holder.children().find(|c| c.kind() == K::MAP_LITERAL) else {
        return refuse(&holder, "the properties must be a map of literals (`{key: value}`), not a parameter or an expression");
    };
    for entry in map.children().filter(|c| c.kind() == K::MAP_ENTRY) {
        let (key, value) = self::entry(&entry)?;
        if out
            .insert(key.clone(), (literal(&value)?, offset(&value)))
            .is_some()
        {
            return refuse(&entry, format!("the property `{key}` is given twice"));
        }
    }
    Ok(out)
}

/// A literal value: string, number, boolean, null, or a list or map of these.
fn literal(n: &SyntaxNode) -> Res<Value> {
    let bad = || {
        refuse(n, format!("a property value must be a literal (string, number, boolean, null, list or map of these), not `{}`", text(n)))
    };
    match n.kind() {
        K::STRING_LITERAL => unquote(&text(n))
            .map(Value::String)
            .or_else(|m| refuse(n, m)),
        K::NUMBER_LITERAL => number(&text(n), false).or_else(|m| refuse(n, m)),
        K::BOOLEAN_LITERAL => Ok(Value::Bool(text(n).eq_ignore_ascii_case("true"))),
        K::UNARY_ADD_SUB_EXPR => {
            let t = text(n);
            let operand = n
                .children()
                .next()
                .filter(|c| c.kind() == K::NUMBER_LITERAL);
            match (operand, t.chars().next()) {
                (Some(o), Some(sign @ ('-' | '+'))) => {
                    number(&text(&o), sign == '-').or_else(|m| refuse(n, m))
                }
                _ => bad(),
            }
        }
        K::LIST_LITERAL => n
            .children()
            .map(|c| literal(&c))
            .collect::<Res<Vec<_>>>()
            .map(Value::List),
        K::MAP_LITERAL => {
            let mut map = BTreeMap::new();
            for entry in n.children().filter(|c| c.kind() == K::MAP_ENTRY) {
                let (key, value) = self::entry(&entry)?;
                map.insert(key, literal(&value)?);
            }
            Ok(Value::Map(map))
        }
        _ if text(n).eq_ignore_ascii_case("null") => Ok(Value::Null),
        _ => bad(),
    }
}

fn number(t: &str, negative: bool) -> Result<Value, String> {
    let t = t.replace('_', "");
    let sign = if negative { -1 } else { 1 };
    let int = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        i64::from_str_radix(h, 16).ok()
    } else if t.len() > 1 && t.starts_with('0') && t.bytes().all(|b| b.is_ascii_digit()) {
        i64::from_str_radix(&t[1..], 8).ok()
    } else {
        t.parse::<i64>().ok()
    };
    match (int, t.parse::<f64>()) {
        (Some(i), _) => Ok(Value::Int(sign * i)),
        (None, Ok(f)) if f.is_finite() && t.bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) => {
            Ok(Value::Float(sign as f64 * f))
        }
        _ => Err(format!(
            "the number `{t}` is out of range or not a decimal number"
        )),
    }
}

/// The text of a quoted string literal, escapes resolved.
fn unquote(t: &str) -> Result<String, String> {
    let inner = t.get(1..t.len().saturating_sub(1)).unwrap_or_default();
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next() {
            Some('n') => '\n',
            Some('t') => '\t',
            Some('r') => '\r',
            Some('b') => '\u{8}',
            Some('f') => '\u{c}',
            Some(c @ ('\\' | '\'' | '"')) => c,
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                u32::from_str_radix(&hex, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| format!("the escape `\\u{hex}` is not a character"))?
            }
            other => {
                return Err(format!(
                    "the escape `\\{}` is not known",
                    other.map(String::from).unwrap_or_default()
                ))
            }
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> LiteralNode {
        graph_literal(&format!("CREATE ({text})"), "CONTAINS")
            .unwrap()
            .nodes
            .remove(0)
    }

    #[test]
    fn strings_numbers_and_nested_values() {
        let n = one(
            r#"a {s: 'it\'s\né', h: 0x1F, o: 010, e: 1.5e2, neg: -3, plus: +4, l: [[1], {k: null}], b: false}"#,
        );
        let p = &n.props;
        assert_eq!(p["s"], Value::String("it's\né".into()));
        assert_eq!(
            (&p["h"], &p["o"], &p["neg"], &p["plus"]),
            (
                &Value::Int(31),
                &Value::Int(8),
                &Value::Int(-3),
                &Value::Int(4)
            )
        );
        assert_eq!(p["e"], Value::Float(150.0));
        assert_eq!(p["b"], Value::Bool(false));
        assert!(matches!(&p["l"], Value::List(l) if l.len() == 2));
    }

    #[test]
    fn refusals_have_offsets_in_bytes() {
        let e = graph_literal("CREATE (a {x: 99999999999999999999})", "CONTAINS").unwrap_err();
        assert_eq!(e.offset, 14);
        let e = graph_literal("CREATE (a {x: 1, x: 2})", "CONTAINS").unwrap_err();
        assert!(e.message.contains("twice"), "{e:?}");
        let e = graph_literal("CREATE (a:T:U {labels: 1})", "CONTAINS").unwrap_err();
        assert!(e.message.contains("labels"), "{e:?}");
    }

    #[test]
    fn a_generated_id_is_not_taken_by_a_later_name() {
        let e = graph_literal("CREATE (), (n1)", "CONTAINS").unwrap_err();
        assert!(e.message.contains("generated"), "{e:?}");
    }
}
