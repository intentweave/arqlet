//! Provisional (ADR 0021): the openCypher front end of the Arqlet query layer.
//!
//! [`check`] parses a query with decypher and runs the **guard**; together with the lowering, which refuses what it
//! cannot lower (operators such as `^` and `||`, pattern expressions), every construct either runs correctly or is
//! rejected, never silently changed. The guard walks the syntax tree for what is outside the first release (writes, procedures,
//! subqueries, unknown functions, `RETURN *`), then the HIR's patterns for what the executor does not run yet (path selectors such as
//! `shortestPath`, quantified paths, `WHERE` inside a pattern, path variables). The lowering never sees those.
//!
//! [`lower`] then turns a checked query into a plan of `arqlet-query`, and [`run`] lowers and executes it. The lowering
//! reads decypher's HIR only, the order of the columns included.
#![forbid(unsafe_code)]

mod literal;
mod lower;
pub mod reach;

pub use literal::{graph_literal, GraphLiteral, LiteralEdge, LiteralError, LiteralNode};

pub use lower::{lower, lower_write, run_write};

use arqlet_query::{execute, GraphStore, Limits, QueryError, ResultSet, Value};
use decypher::hir::expr::ExprKind;
use decypher::hir::ops::{MatchMode, Operation};
use decypher::hir::pattern::{GraphPattern, PathCount, PathMode, PathSelector, RelationshipLength};
use decypher::hir::HirQuery;
use decypher::syntax::{SyntaxElement, SyntaxKind as K, SyntaxNode};
use std::collections::BTreeMap;

/// Checks, lowers and executes a query over a store. `params` are the values of the `$name` parameters.
pub fn run(
    query: &str,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
) -> Result<ResultSet, QueryError> {
    execute(&lower(query)?, store, params, limits)
}

/// Splits a leading `EXPLAIN` from a query (provisional, #411): `(true, the query with the keyword blanked)` when the query
/// starts with the keyword `EXPLAIN` (after white space and comments), else `(false, the query as it is)`. It reads the first
/// word only, so it costs nothing in proportion to the query and no query is parsed for it. The text keeps its length, so that
/// positions in messages stay those of the original. `PROFILE` and `CYPHER` options are left in place and stay unsupported; a
/// query beyond [`MAX_QUERY_BYTES`] is returned as it is (the lowering refuses it before parsing); a text that does not parse
/// after the keyword is refused by the lowering as ever.
pub fn split_explain(query: &str) -> (bool, String) {
    let keep = || (false, query.to_string());
    if query.len() > MAX_QUERY_BYTES {
        return keep();
    }
    let mut rest = query;
    loop {
        let trimmed = rest.trim_start();
        if let Some(after) = trimmed.strip_prefix("//") {
            rest = after.find('\n').map_or("", |n| &after[n..]);
        } else if let Some(after) = trimmed.strip_prefix("/*") {
            match after.find("*/") {
                Some(n) => rest = &after[n + 2..],
                None => return keep(),
            }
        } else {
            rest = trimmed;
            break;
        }
    }
    let at = query.len() - rest.len();
    let word = rest.as_bytes().get(..7);
    let ends = rest[7.min(rest.len())..]
        .chars()
        .next()
        .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
    if !word.is_some_and(|w| w.eq_ignore_ascii_case(b"explain")) || !ends {
        return keep();
    }
    let mut text = String::with_capacity(query.len());
    text.push_str(&query[..at]);
    text.push_str("       ");
    text.push_str(&query[at + 7..]);
    (true, text)
}

/// The longest query accepted, in bytes (provisional). decypher itself refuses expressions nested deeper than 128 levels.
pub const MAX_QUERY_BYTES: usize = 64 * 1024;

/// The functions the layer knows (provisional, ADR 0021, "The function table"): the aggregates and the scalar functions.
/// A function that is not listed is rejected, not passed on: decypher accepts any name.
pub const FUNCTIONS: &[&str] = &[
    "avg",
    "btrim",
    "coalesce",
    "collect",
    "count",
    "elementid",
    "endnode",
    "id",
    "labels",
    "left",
    "ltrim",
    "max",
    "min",
    "nodes",
    "relationships",
    "rels",
    "length",
    "replace",
    "reverse",
    "right",
    "rtrim",
    "size",
    "split",
    "startnode",
    "substring",
    "sum",
    "tolower",
    "tostring",
    "toupper",
    "trim",
    "type",
];

/// Checks a query: `Ok` when it is valid openCypher and uses nothing the guard rejects.
///
/// An `Err` of class `Syntax` means the query is not valid Cypher; of class `Unsupported`, that it is valid but outside
/// what this layer runs (a write, a procedure, a construct of the ADR's "Later" column, an unknown function, a query
/// beyond [`MAX_QUERY_BYTES`]). The message names the construct.
pub fn check(query: &str) -> Result<(), QueryError> {
    checked(query).map(|_| ())
}

/// [`check`], returning the HIR for the lowering.
fn checked(query: &str) -> Result<HirQuery, QueryError> {
    checked_with(query, false)
}

/// [`checked`]; with `writes` the guard lets `CREATE`, `SET`, `REMOVE` and `DELETE` through (ADR 0039, step 1: only
/// [`lower_write`] asks for it, and it refuses what it does not lower). `REMOVE` of a property is a write since the addendum
/// of ADR 0021 (writes); `MERGE` of one node or one relationship between bound nodes is a write too (built 2026-12-10); `FOREACH` stays refused.
fn checked_with(query: &str, writes: bool) -> Result<HirQuery, QueryError> {
    if query.len() > MAX_QUERY_BYTES {
        return Err(QueryError::unsupported(format!(
            "the query is {} bytes; the limit is {MAX_QUERY_BYTES}",
            query.len()
        )));
    }
    let parsed = decypher::parse_cst(query);
    if let Some(first) = parsed.errors.first() {
        return Err(QueryError::syntax(first.to_string()));
    }
    guard(&parsed.tree, writes)?;
    // The AST and the HIR are built from the same tree and can still refuse what the tree accepts.
    let hir = decypher::analyze(query).map_err(|e| {
        // A construct decypher reads but its HIR does not carry (for example a `GROUP BY` key that is not returned) is a
        // valid query this layer does not run, not a syntax error.
        match e.kind() {
            decypher::ErrorKind::Unsupported { production } => QueryError::unsupported(format!(
                "{production} is not supported (a Cypher 25 or GQL form this layer does not run)"
            )),
            _ => {
                let message = e.to_string();
                // `id(r)` of the list of edges of a variable-length step (#768): name the spelling that runs.
                let hint = if message.contains("`id()`") && message.contains("but got a List") {
                    "; the ids of the edges of a variable-length path are `UNWIND r AS e RETURN DISTINCT id(e)`"
                } else {
                    ""
                };
                QueryError::syntax(format!("{message}{hint}"))
            }
        }
    })?;
    guard_union(&hir)?;
    guard_declarations(&hir)?;
    guard_patterns(&hir, false)?;
    Ok(hir)
}

/// The lowering runs a `UNION` that is the whole query, each branch without a `UNION` of its own. A `UNION` after a
/// `NEXT`, before one, beside other clauses, or inside a branch (`{ A UNION B } UNION C`, `{ A UNION B } NEXT …`) is refused
/// here, so that the guard and the lowering agree.
fn guard_union(hir: &HirQuery) -> Result<(), QueryError> {
    let has_union = |q: &HirQuery| {
        q.parts
            .iter()
            .flat_map(|p| &p.operations)
            .any(|op| matches!(op, Operation::Union(_)))
    };
    if !has_union(hir) {
        return Ok(());
    }
    let alone = matches!(hir.parts.as_slice(), [part] if matches!(part.operations.as_slice(), [Operation::Union(_)]));
    let nested = hir
        .parts
        .iter()
        .flat_map(|p| &p.operations)
        .any(|op| matches!(op, Operation::Union(u) if u.branches.iter().any(has_union)));
    if !alone || nested {
        return Err(QueryError::unsupported(
            "a UNION inside a query is not supported: it must be the whole query, and its parts may not contain one (braced \
             queries and NEXT included)",
        ));
    }
    Ok(())
}

/// `LET n = …` and `WITH *, … AS n` reach the HIR as two items of one projection with the name `n`: the star's copy of the
/// variable in scope and the new one. GQL and openCypher refuse that (as decypher does for `WITH n, … AS n`); the lowering
/// would let the new one replace the old.
fn guard_declarations(hir: &HirQuery) -> Result<(), QueryError> {
    for op in hir.parts.iter().flat_map(|p| &p.operations) {
        match op {
            Operation::Project(p) => {
                let mut names = std::collections::BTreeSet::new();
                for item in &p.items {
                    let name = &hir.arenas.bindings.get(item.alias).name;
                    if !names.insert(name.as_str()) {
                        return Err(QueryError::syntax(format!(
                            "variable `{name}` is declared twice (LET or WITH * names a variable that is already in scope)"
                        )));
                    }
                }
            }
            Operation::Union(u) => u.branches.iter().try_for_each(guard_declarations)?,
            _ => {}
        }
    }
    for (_, expr) in hir.arenas.expressions.iter() {
        if let ExprKind::ExistsSubquery(sub) = &expr.kind {
            guard_declarations(&sub.query)?;
        }
    }
    Ok(())
}

/// Rejects the first pattern of a `MATCH` or `OPTIONAL MATCH` that uses what the executor does not run yet.
fn guard_patterns(hir: &HirQuery, nested: bool) -> Result<(), QueryError> {
    for op in hir.parts.iter().flat_map(|p| &p.operations) {
        match op {
            Operation::Match(m) | Operation::OptionalMatch(m) => {
                if m.mode != MatchMode::DifferentRelationships {
                    return Err(QueryError::unsupported(
                        "the match mode REPEATABLE ELEMENTS is not supported; a MATCH binds each relationship once",
                    ));
                }
                pattern_support(&m.pattern, nested)?
            }
            Operation::Union(u) => u
                .branches
                .iter()
                .try_for_each(|b| guard_patterns(b, nested))?,
            _ => {}
        }
    }
    // The subqueries of `EXISTS { … }` have a HIR of their own, in the expressions of this one.
    for (_, expr) in hir.arenas.expressions.iter() {
        if let ExprKind::ExistsSubquery(sub) = &expr.kind {
            guard_patterns(&sub.query, true)?;
            guard_exists_body(&sub.query)?;
        }
    }
    Ok(())
}

/// What may stand in the body of `EXISTS { … }`: matching, filtering and plain projections. An aggregation, a sort, a
/// cut or a `DISTINCT` would make the subquery a query of its own, whose rows the test does not count.
fn guard_exists_body(query: &HirQuery) -> Result<(), QueryError> {
    for op in query.parts.iter().flat_map(|p| &p.operations) {
        let what = match op {
            Operation::Aggregate(_) => "an aggregation",
            Operation::Sort(_) => "ORDER BY",
            Operation::Skip(_) => "SKIP",
            Operation::Limit(_) => "LIMIT",
            Operation::Union(_) => "UNION",
            Operation::Project(p) if p.distinct => "DISTINCT",
            _ => continue,
        };
        return Err(QueryError::unsupported(format!(
            "{what} inside EXISTS is not supported yet (only MATCH, OPTIONAL MATCH, WHERE, UNWIND and WITH or RETURN of \
             plain expressions run inside EXISTS)"
        )));
    }
    Ok(())
}

/// Why a pattern is not run, as an error, or `Ok` when it is. `nested`: the pattern is inside `EXISTS` or is a pattern
/// predicate, where path selectors and path variables are not run.
fn pattern_support(pattern: &GraphPattern, nested: bool) -> Result<(), QueryError> {
    let selected = |p: &decypher::hir::pattern::PathPattern| p.selector != PathSelector::All;
    let one = |c: &PathCount| matches!(c, PathCount::Fixed(n) if n.get() == 1);
    let supported_selector = |p: &decypher::hir::pattern::PathPattern| match &p.selector {
        PathSelector::All => true,
        PathSelector::Shortest(c) | PathSelector::ShortestGroups(c) => one(c),
        PathSelector::Any(_) => false,
    };
    let reason = if pattern.paths.iter().any(|p| !supported_selector(p)) {
        "only shortestPath and allShortestPaths (ANY SHORTEST, ALL SHORTEST) are supported as path selectors; ANY, SHORTEST k \
         and SHORTEST k GROUPS are not (ADR 0021, Later). Use `shortestPath((a)-[*..n]->(b))` for one shortest path, or \
         `allShortestPaths` for all of them"
    } else if nested && pattern.paths.iter().any(selected) {
        "shortestPath and allShortestPaths are not supported inside EXISTS or a pattern predicate (ADR 0021, Later)"
    } else if pattern.paths.iter().any(selected) && !shortest_shape(pattern) {
        "shortestPath and allShortestPaths take a pattern of two nodes and one variable-length relationship \
         (`shortestPath((a)-[:T*..n]->(b))`) of at least 0 or 1 hops, and nothing else in the same MATCH pattern \
         (a minimum above 1 is not supported)"
    } else if pattern
        .paths
        .iter()
        .any(|p| p.mode.is_some_and(|m| m != PathMode::Trail))
    {
        "the path modes WALK and ACYCLIC are not supported; a pattern matches trails (no edge twice). To ask whether a node \
         is reachable, use `RETURN DISTINCT b` over a variable-length step `(a)-[*1..n]->(b)`"
    } else if !pattern.quantified.is_empty() {
        "quantified paths and path patterns are not supported yet (ADR 0021, Later). For one relationship, write the \
         variable-length step instead: `(a)-[:T*1..3]->(b)` for `(a)-[:T]->{1,3}(b)`"
    } else if pattern.nodes.iter().any(|n| n.predicate.is_some())
        || pattern.relationships.iter().any(|r| r.predicate.is_some())
    {
        "WHERE inside a node or relationship pattern is not supported yet (ADR 0021, Later). Put the condition in the WHERE \
         of the MATCH after the pattern (`MATCH (a)-[r:T]->(b) WHERE r.w > 0`); equality can also go in the property map \
         (`{w: 1}`)"
    } else if pattern
        .paths
        .iter()
        .any(|p| p.binding.is_some() && (nested || p.relationships.len() != 1))
    {
        "a path variable is supported for a pattern of exactly one relationship (`p = (a)-[r:T*1..3]->(b)`), outside \
         EXISTS and pattern predicates (ADR 0021, Later). Name the relationships and nodes instead of the path, or split a \
         longer pattern into several MATCH clauses"
    } else {
        return Ok(());
    };
    Err(QueryError::unsupported(reason))
}

/// The pattern of a path selector: one path, two different nodes, one relationship of variable length with a minimum of
/// 0 or 1 (`None` is 1).
fn shortest_shape(pattern: &GraphPattern) -> bool {
    let [rel] = pattern.relationships.as_slice() else {
        return false;
    };
    pattern.paths.len() == 1
        && pattern.nodes.len() == 2
        && pattern.quantified.is_empty()
        && rel.left != rel.right
        && rel.type_expression.is_none()
        && matches!(rel.length, RelationshipLength::Variable { min, .. } if min.unwrap_or(1) <= 1)
}

/// Walks the syntax tree in document order and rejects the first construct outside the first release.
fn guard(tree: &SyntaxNode, writes: bool) -> Result<(), QueryError> {
    for element in tree.descendants_with_tokens() {
        if let Some(reason) = reject(&element, writes) {
            return Err(QueryError::unsupported(reason));
        }
    }
    Ok(())
}

/// Why an element of the syntax tree is not run, or `None` when it is.
fn reject(element: &SyntaxElement, writes: bool) -> Option<String> {
    let kind = element.kind();
    let reason = match kind {
        K::CREATE_CLAUSE | K::MERGE_CLAUSE | K::SET_CLAUSE | K::REMOVE_CLAUSE | K::DELETE_CLAUSE
            if writes =>
        {
            return None
        }
        K::FOREACH_CLAUSE if writes => "FOREACH is not part of the writes built so far (ADR 0039)",
        // Writes and administration: the first release only reads.
        K::CREATE_CLAUSE | K::MERGE_CLAUSE | K::SET_CLAUSE | K::DELETE_CLAUSE | K::REMOVE_CLAUSE | K::FOREACH_CLAUSE => {
            "a write (CREATE, MERGE, SET, DELETE, REMOVE, FOREACH) is outside the first release, which only reads"
        }
        // EXPLAIN and PROFILE ask for a plan, not rows; CYPHER options pick a version or a runtime.
        K::QUERY_OPTION => "query options (EXPLAIN, PROFILE, CYPHER …) are not supported",
        K::LOAD_CSV_CLAUSE => "LOAD CSV is outside the first release",
        K::CREATE_INDEX | K::DROP_INDEX | K::CREATE_CONSTRAINT | K::DROP_CONSTRAINT | K::SCHEMA_COMMAND | K::SHOW_CLAUSE | K::USE_CLAUSE => {
            "schema and administration commands are outside the first release"
        }
        // Procedures and CALL subqueries: only procedures the layer defines will be allowed, and none exists yet.
        K::STANDALONE_CALL | K::IN_QUERY_CALL | K::CALL_SUBQUERY_CLAUSE => {
            "CALL (a procedure or a subquery) is outside the first release; no procedure is defined yet"
        }
        // The ADR's "Later" column.
        K::COUNT_SUBQUERY | K::COLLECT_SUBQUERY => {
            "COUNT and COLLECT subqueries are not supported yet (ADR 0021, Later)"
        }
        K::TILDE_EQ => "regular expressions (=~) are not supported yet (ADR 0021, Later)",
        K::STAR => {
            let items = element.parent()?;
            if items.kind() == K::PROJECTION_ITEMS && items.ancestors().any(|a| a.kind() == K::RETURN_CLAUSE) {
                "RETURN * is not supported yet"
            } else {
                return None;
            }
        }
        // `LET a = count(*)` would be read as `WITH *, count(*) AS a`, which groups by every variable; GQL does not define an
        // aggregate there.
        K::WITH_CLAUSE => {
            let node = element.as_node()?;
            let is_let = node.first_token().is_some_and(|t| t.text().eq_ignore_ascii_case("let"));
            let aggregate = |n: &SyntaxNode| {
                n.kind() == K::FUNCTION_INVOCATION
                    && n.children().find(|c| c.kind() == K::FUNCTION_NAME).is_some_and(|c| {
                        ["avg", "collect", "count", "max", "min", "sum"]
                            .iter()
                            .any(|f| f.eq_ignore_ascii_case(c.text().to_string().trim()))
                    })
            };
            if is_let && node.descendants().any(|n| aggregate(&n)) {
                "an aggregate inside LET is not supported: GQL does not define it (use RETURN or WITH to aggregate)"
            } else {
                return None;
            }
        }
        K::FUNCTION_INVOCATION => {
            let node = element.as_node()?;
            let name = node
                .children()
                .find(|c| c.kind() == K::FUNCTION_NAME)
                .map(|c| c.text().to_string())
                .unwrap_or_default();
            if FUNCTIONS.iter().any(|f| f.eq_ignore_ascii_case(name.trim())) {
                return None;
            }
            // `all(x IN list WHERE pred)` and its kin (#518): a call with the `x IN list WHERE …` form inside; `all(x)` is a
            // call of a function that does not exist.
            if ["all", "any", "none", "single"]
                .iter()
                .any(|f| f.eq_ignore_ascii_case(name.trim()))
                && node.children().any(|c| {
                    c.kind() == K::FILTER_EXPRESSION
                        && c.children().any(|w| w.kind() == K::WHERE_CLAUSE)
                })
            {
                return None;
            }
            if name.trim().eq_ignore_ascii_case("exists") {
                return Some(
                    "`exists(n.prop)` (property existence) is not supported: write `n.prop IS NOT NULL` \
                     (`exists((pattern))` and `EXISTS { … }` are supported)"
                        .to_string(),
                );
            }
            return Some(format!("the function `{}` is not in the function table", name.trim()));
        }
        _ => return None,
    };
    Some(reason.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arqlet_query::ErrorClass;

    fn class(query: &str) -> Option<ErrorClass> {
        check(query).err().map(|e| e.class)
    }

    #[test]
    fn plain_reads_pass() {
        for q in [
            "MATCH (n:Person) RETURN n",
            "MATCH (a)-[r:KNOWS]->(b) WHERE a.age > 3 RETURN a.name, count(b) AS c ORDER BY c DESC LIMIT 5",
            "MATCH (a)-[:KNOWS*1..3]->(b) RETURN DISTINCT b",
            "OPTIONAL MATCH (n) WITH n, count(*) AS k RETURN n, k",
            "UNWIND [1, 2, 3] AS x RETURN x * 2",
        ] {
            assert_eq!(class(q), None, "{q}");
        }
    }

    #[test]
    fn a_variable_length_path_is_not_a_quantified_path() {
        assert_eq!(class("MATCH (a)-[:K*2..4]->(b) RETURN b"), None);
        assert_eq!(class("MATCH (a)-[:K*]->(b) RETURN b"), None);
    }

    #[test]
    fn syntax_errors_are_syntax_errors() {
        for q in ["MATCH (n RETURN n", "MATCH (n) RETRUN n", "RETURN", ""] {
            assert_eq!(class(q), Some(ErrorClass::Syntax), "{q:?}");
        }
    }

    // One test per pattern construct the executor does not run yet: the guard reads it from the HIR.

    fn unsupported_naming(query: &str, construct: &str) {
        let e = check(query).unwrap_err();
        assert_eq!(e.class, ErrorClass::Unsupported, "{query}: {e}");
        assert!(e.message.contains(construct), "{query}: {e}");
    }

    #[test]
    fn shortest_paths_pass_and_the_other_selectors_are_rejected() {
        for q in [
            "MATCH p = shortestPath((a)-[*..5]-(b)) RETURN p",
            "MATCH p = allShortestPaths((a)-[:T*]->(b)) RETURN p",
            "MATCH p = SHORTESTPATH((a)-[*0..]-(b)) RETURN p",
            "MATCH p = shortestPath((a:X {k: 1})<-[r:T*1..4 {w: 2}]-(b:Y)) RETURN length(p), nodes(p)",
            "MATCH ANY SHORTEST (a)-[*]-(b) RETURN b",
            "OPTIONAL MATCH ALL SHORTEST (a)-[*]-(b) RETURN b",
            "MATCH SHORTEST 1 GROUPS (a)-[*]-(b) RETURN b",
            "MATCH SHORTEST 1 (a)-[*]-(b) RETURN b",
            "MATCH p = (a)-[r*1..3]->(b) RETURN relationships(p), rels(p)",
            "MATCH p = (a)-->(b) RETURN length(p)",
        ] {
            assert_eq!(class(q), None, "{q}");
        }
        for q in [
            "MATCH SHORTEST 2 (a)-[*]-(b) RETURN b",
            "MATCH ANY (a)-->(b) RETURN b",
            "MATCH ANY 3 (a)-[*]->(b) RETURN b",
        ] {
            unsupported_naming(q, "path selectors");
        }
        // Outside the shape the executor runs: one variable-length relationship, a minimum of 0 or 1, nothing else beside.
        for q in [
            "MATCH p = shortestPath((a)-[*2..4]-(b)) RETURN p",
            "MATCH p = shortestPath((a)-->(b)) RETURN p",
            "MATCH p = shortestPath((a)-[*]-(b)-[*]-(c)) RETURN p",
            "MATCH p = shortestPath((a)-[*]-(b)), (c)-->(d) RETURN p",
        ] {
            unsupported_naming(q, "shortestPath and allShortestPaths take a pattern");
        }
    }

    #[test]
    fn let_refuses_a_name_in_scope_and_an_aggregate() {
        for q in [
            "MATCH (n) LET n = 1 RETURN n",
            "LET a = 1 LET a = 2 RETURN a",
            "MATCH (n) WITH *, 1 AS n RETURN n",
        ] {
            assert_eq!(class(q), Some(ErrorClass::Syntax), "{q}");
        }
        assert_eq!(class("MATCH (n) WITH n.age AS n RETURN n"), None);
        assert_eq!(class("MATCH (n) LET a = 1 LET b = a RETURN b"), None);
        unsupported_naming(
            "MATCH (n) LET c = count(*) RETURN c",
            "aggregate inside LET",
        );
        unsupported_naming(
            "MATCH (n) LET c = size(collect(n)) RETURN c",
            "aggregate inside LET",
        );
    }

    #[test]
    fn group_by_with_an_unreturned_key_is_unsupported() {
        unsupported_naming("MATCH (n) RETURN count(*) AS c GROUP BY n.name", "GROUP BY");
        assert_eq!(
            class("MATCH (n) RETURN n.name AS k, count(*) AS c GROUP BY k"),
            None
        );
    }

    #[test]
    fn a_union_must_be_the_whole_query() {
        for q in [
            "{RETURN 1 AS x UNION RETURN 2 AS x} NEXT RETURN x AS y",
            "RETURN 1 AS x NEXT RETURN x UNION RETURN 2 AS x",
            "{RETURN 1 AS x UNION RETURN 2 AS x} UNION RETURN 3 AS x",
        ] {
            unsupported_naming(q, "UNION inside a query");
        }
        for q in [
            "{RETURN 1 AS x UNION RETURN 2 AS x}",
            "{RETURN 1 AS x} UNION ALL {RETURN 2 AS x}",
        ] {
            assert_eq!(class(q), None, "{q}");
        }
    }

    #[test]
    fn the_selector_all_is_a_plain_pattern() {
        assert_eq!(class("MATCH ALL (a)-->(b) RETURN b"), None);
    }

    #[test]
    fn quantified_paths_are_rejected() {
        for q in [
            "MATCH (a)-[:KNOWS]->{1,3}(b) RETURN b",
            "MATCH (a)-[:KNOWS]->{,3}(b) RETURN b",
            "MATCH (a)-[:KNOWS]->+(b) RETURN b",
            "MATCH (a)-[:KNOWS]->*(b) RETURN b",
            "MATCH (a)((x)-[:K]->(y)){2}(b) RETURN b",
            "OPTIONAL MATCH (a)((x)-[:K]->(y)){1,2}(b) RETURN b",
        ] {
            unsupported_naming(q, "quantified paths");
        }
    }

    #[test]
    fn where_inside_a_pattern_is_rejected() {
        for q in [
            "MATCH (n WHERE n.age > 3) RETURN n",
            "MATCH (a)-[r:K WHERE r.x > 1]->(b) RETURN a",
            "OPTIONAL MATCH (a)-->(b WHERE b.x = 1) RETURN a",
        ] {
            unsupported_naming(q, "WHERE inside");
        }
    }

    #[test]
    fn match_and_path_modes_other_than_the_default_are_rejected() {
        unsupported_naming(
            "MATCH REPEATABLE ELEMENTS (a)-->(b) RETURN b",
            "REPEATABLE ELEMENTS",
        );
        unsupported_naming(
            "OPTIONAL MATCH REPEATABLE ELEMENTS (a)-->(b) RETURN b",
            "REPEATABLE ELEMENTS",
        );
        unsupported_naming("MATCH ALL WALK (a)-->(b) RETURN b", "path modes");
        unsupported_naming("MATCH ACYCLIC (a)-->(b) RETURN b", "path modes");
        assert_eq!(
            class("MATCH DIFFERENT RELATIONSHIPS (a)-->(b) RETURN b"),
            None
        );
        assert_eq!(class("MATCH TRAIL (a)-->(b) RETURN b"), None);
    }

    #[test]
    fn a_leading_explain_is_split_off_and_the_rest_lowers() {
        let (explain, rest) = split_explain("explain  MATCH (n) RETURN n");
        assert!(explain);
        assert_eq!(rest.len(), "explain  MATCH (n) RETURN n".len());
        assert!(lower(&rest).is_ok());
        let (explain, rest) = split_explain("MATCH (n) RETURN n");
        assert!(!explain);
        assert_eq!(rest, "MATCH (n) RETURN n");
        // PROFILE stays unsupported; a syntax error is left to the lowering.
        assert!(!split_explain("PROFILE MATCH (n) RETURN n").0);
        // After white space and comments, and only the whole word.
        assert!(split_explain("  // c\n /* d */ EXPLAIN MATCH (n) RETURN n").0);
        assert!(!split_explain("EXPLAINED MATCH (n) RETURN n").0);
        assert!(!split_explain("MATCH (n) RETURN n // EXPLAIN").0);
        // A query beyond the size limit is not looked at; the lowering refuses it before parsing.
        let long = format!("EXPLAIN MATCH (n) RETURN n{}", " ".repeat(MAX_QUERY_BYTES));
        assert!(!split_explain(&long).0);
        assert!(lower(&long).is_err());
        // The keyword alone or with a broken rest is a syntax error of the lowering, as ever.
        let (explain, rest) = split_explain("EXPLAIN MATCH (");
        assert!(explain && lower(&rest).is_err());
    }

    #[test]
    fn query_options_are_rejected() {
        for q in [
            "EXPLAIN MATCH (n) RETURN n",
            "PROFILE MATCH (n) RETURN n",
            "CYPHER runtime=slotted MATCH (n) RETURN n",
        ] {
            unsupported_naming(q, "query options");
        }
    }

    #[test]
    fn a_path_variable_needs_one_relationship() {
        unsupported_naming("MATCH p = (a)-->(b)-->(c) RETURN p", "path variable");
        unsupported_naming("MATCH p = (a) RETURN p", "path variable");
        unsupported_naming(
            "MATCH (n) WHERE EXISTS { MATCH p = (n)-->(m) } RETURN n",
            "path variable",
        );
    }

    #[test]
    fn a_pattern_in_a_union_branch_is_guarded() {
        unsupported_naming(
            "MATCH (a) RETURN a UNION MATCH (a WHERE a.x = 1) RETURN a",
            "WHERE inside",
        );
    }

    #[test]
    fn where_after_match_is_not_where_inside_a_pattern() {
        assert_eq!(class("MATCH (n) WHERE n.age > 3 RETURN n"), None);
        assert_eq!(class("MATCH (a)-[r:K]->(b) WHERE r.x > 1 RETURN a"), None);
    }

    #[test]
    fn unknown_functions_are_rejected() {
        let e = check("RETURN foo_bar(1) AS x").unwrap_err();
        assert_eq!(e.class, ErrorClass::Unsupported);
        assert!(e.message.contains("foo_bar"), "{e}");
        assert_eq!(
            class("MATCH (n) RETURN COUNT(n), Sum(n.x), collect(n)"),
            None
        );
    }

    // The rest of what the first release does not run.

    #[test]
    fn writes_procedures_and_subqueries_are_rejected() {
        for q in [
            "CREATE (n:Person {name: 'x'})",
            "MATCH (n) DETACH DELETE n",
            "MATCH (n) SET n.x = 1",
            "MERGE (n:Person {id: 1})",
            "MATCH (n) REMOVE n.x",
            "CALL db.index.vector.queryNodes('e', 5, $v) YIELD node RETURN node",
            "MATCH (a) WHERE COUNT { (a)-[:K]->() } > 1 RETURN a",
            "MATCH (a) RETURN COLLECT { MATCH (a)-[:K]->(b) RETURN b } AS bs",
            "MATCH (n) WHERE n.name =~ 'B.*' RETURN n",
        ] {
            assert_eq!(class(q), Some(ErrorClass::Unsupported), "{q}");
        }
    }

    #[test]
    fn exists_and_pattern_predicates_pass_and_are_guarded_inside() {
        for q in [
            "MATCH (n) WHERE (n)-[:K]->() RETURN n",
            "MATCH (n) WHERE NOT (n)<-[:K]-() RETURN n",
            "MATCH (n) WHERE exists((n)-->()) RETURN n",
            "MATCH (n) WHERE EXISTS { (n)-->() } RETURN n",
            "MATCH (n) WHERE EXISTS { MATCH (n)-->(m) WHERE m.x > 1 } RETURN n",
            "MATCH (n) WHERE EXISTS { MATCH (n)-->(m) WHERE EXISTS { (m)-->() } } RETURN n",
        ] {
            assert_eq!(class(q), None, "{q}");
        }
        // What the executor does not run is refused inside the subquery as it is outside.
        unsupported_naming(
            "MATCH (n) WHERE EXISTS { MATCH p = shortestPath((n)-[*]-(m)) } RETURN n",
            "inside EXISTS",
        );
        unsupported_naming(
            "MATCH (n) WHERE EXISTS { MATCH (n)-[:K]->{1,2}(m) } RETURN n",
            "quantified paths",
        );
        unsupported_naming(
            "MATCH (n) WHERE EXISTS { MATCH (n)-->(m WHERE m.x = 1) } RETURN n",
            "WHERE inside a node",
        );
        unsupported_naming(
            "MATCH (n) WHERE EXISTS { MATCH (n)-->(m) RETURN count(m) AS c } RETURN n",
            "an aggregation inside EXISTS",
        );
        unsupported_naming(
            "MATCH (n) WHERE EXISTS { MATCH (n)-->(m) RETURN m LIMIT 1 } RETURN n",
            "LIMIT inside EXISTS",
        );
        unsupported_naming("MATCH (n) WHERE exists(n.x) RETURN n", "property existence");
        // decypher itself refuses a pattern predicate that introduces a variable.
        assert_eq!(
            class("MATCH (n) WHERE (n)-->(m) RETURN n"),
            Some(ErrorClass::Syntax)
        );
    }

    #[test]
    fn return_star_is_rejected() {
        assert_eq!(class("MATCH (n) RETURN *"), Some(ErrorClass::Unsupported));
        assert_eq!(class("MATCH (n) RETURN count(*) AS c"), None);
    }

    #[test]
    fn trim_from_passes_the_guard_and_lowers() {
        // decypher lowers `trim(… FROM …)` to `btrim`, `ltrim` or `rtrim` with the source and, if written, the character.
        for q in [
            "RETURN trim(LEADING 'x' FROM 'xxaxx')",
            "RETURN trim(TRAILING 'x' FROM 'xxaxx')",
            "RETURN trim(BOTH 'x' FROM 'xxaxx')",
            "RETURN trim('x' FROM 'xax')",
            "RETURN trim(LEADING FROM '  a  ')",
            "RETURN trim(TRAILING FROM '  a  ')",
            "RETURN trim(BOTH FROM '  a  ')",
            "RETURN btrim('xax', 'x')",
            "RETURN trim('  a  ')",
            "WITH 'x' AS both RETURN trim(both)",
        ] {
            assert!(check(q).is_ok(), "{q}");
            assert!(lower(q).is_ok(), "{q}");
        }
    }

    #[test]
    fn columns_follow_the_return_in_written_order() {
        let names = |q: &str| -> Vec<String> {
            lower(q)
                .unwrap()
                .columns
                .into_iter()
                .map(|c| c.name)
                .collect()
        };
        assert_eq!(
            names("MATCH (n) RETURN count(*) AS c, n.x, n.y AS `a``b`"),
            ["c", "n.x", "a`b"]
        );
        assert_eq!(
            names("MATCH (`my node`) RETURN `my node`.`a b`"),
            ["`my node`.`a b`"]
        );
        // A name ends at the item's last token: the whitespace and comments that follow are not part of it.
        assert_eq!(names("MATCH (a) RETURN a.age + 1 LIMIT 1"), ["a.age + 1"]);
        assert_eq!(
            names("MATCH (a) RETURN a.age > 3 /* c */ , count(a) + 1\n"),
            ["a.age > 3", "count(a) + 1"]
        );
        assert!(lower("MATCH (a) RETURN a.age + 1 , a.age + 1   ").is_err());
    }

    #[test]
    fn a_query_beyond_the_size_limit_is_unsupported_not_parsed() {
        let long = format!("RETURN {}", "1 + ".repeat(MAX_QUERY_BYTES / 4) + "1");
        let e = check(&long).unwrap_err();
        assert_eq!(e.class, ErrorClass::Unsupported);
        assert!(e.message.contains("limit"), "{e}");
    }

    #[test]
    fn deep_nesting_is_refused_by_the_parser_not_a_stack_overflow() {
        let deep = format!("RETURN {}1{}", "(".repeat(5000), ")".repeat(5000));
        assert!(check(&deep).is_err());
    }
}
