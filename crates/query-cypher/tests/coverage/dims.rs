//! The grammar of the generated queries: the dimensions and their levels, the constraints between them, the greedy covering
//! array (pairwise for the pull request tier, 3-way for the nightly tier) and the text of a case. No dependency, nothing
//! random: the same dimensions give the same cases on every run.

use serde_json::{json, Value as Json};
use std::collections::BTreeSet;

pub struct Dim {
    pub name: &'static str,
    pub levels: &'static [&'static str],
}

pub const PAT: usize = 0;
pub const DIR: usize = 1;
pub const TYPES: usize = 2;
pub const START: usize = 3;
pub const END: usize = 4;
pub const FILTER: usize = 5;
pub const CLAUSE: usize = 6;
pub const PROJ: usize = 7;
pub const DISTINCT: usize = 8;
pub const ORDER: usize = 9;
pub const SKIP: usize = 10;
pub const LIMIT: usize = 11;
pub const LO: usize = 12;
pub const HI: usize = 13;

/// The dimensions of #500: the pattern (shape, direction, types, bound ends, hops), the clauses around it (`WHERE` with the
/// filters on nodes and paths and `EXISTS`, `WITH`, `OPTIONAL MATCH`), the projection (ids, pairs, counts, reach lists, the
/// edges of the paths, their length, `DISTINCT`) and the modifiers (`ORDER BY`, `SKIP`, `LIMIT`). The first level of each is
/// the default of a corpus case.
pub const DIMS: &[Dim] = &[
    Dim {
        name: "pat",
        levels: &[
            "var",
            "fixed",
            "pathvar",
            "shortest",
            "allshortest",
            "quantified",
        ],
    },
    Dim {
        name: "dir",
        levels: &["out", "in", "both"],
    },
    Dim {
        name: "types",
        levels: &["any", "K", "K|L"],
    },
    Dim {
        name: "start",
        levels: &["any", "label", "bound"],
    },
    Dim {
        name: "end",
        levels: &["any", "label", "bound"],
    },
    Dim {
        name: "filter",
        levels: &[
            "none",
            "prop",
            "exists",
            "notexists",
            "redundant",
            "pathlen",
            "edgewhere",
        ],
    },
    Dim {
        name: "clause",
        levels: &["match", "with", "optional"],
    },
    Dim {
        name: "proj",
        levels: &["ids", "pairs", "count", "countby", "reach", "edges", "len"],
    },
    Dim {
        name: "distinct",
        levels: &["yes", "no"],
    },
    Dim {
        name: "order",
        levels: &["none", "asc", "desc"],
    },
    Dim {
        name: "skip",
        levels: &["no", "1"],
    },
    Dim {
        name: "limit",
        levels: &["no", "1", "3"],
    },
    Dim {
        name: "lo",
        levels: &["1", "0", "2"],
    },
    Dim {
        name: "hi",
        levels: &["3", "2", "unbounded"],
    },
];

/// The index of a dimension by name.
pub fn dim_index(name: &str) -> Option<usize> {
    DIMS.iter().position(|d| d.name == name)
}

/// Whether a (partial) assignment can be completed to a query the grammar allows: only the constraints whose dimensions are
/// all assigned are tested.
pub fn valid(p: &[Option<usize>]) -> bool {
    let g = |d: usize| p[d].map(|l| DIMS[d].levels[l]);
    let (pat, proj, clause, filter) = (g(PAT), g(PROJ), g(CLAUSE), g(FILTER));
    // A `WHERE` inside the relationship pattern reads one edge; a quantified relationship has its own quantifier and no list.
    if g(FILTER) == Some("edgewhere") && pat.is_some_and(|p| p != "fixed") {
        return false;
    }
    if pat == Some("quantified") {
        if g(LO).is_some_and(|l| l != "1")
            || g(HI).is_some_and(|h| h != "3")
            || clause.is_some_and(|c| c != "match")
            || matches!(proj, Some("edges" | "len"))
            || matches!(filter, Some("pathlen"))
        {
            return false;
        }
    }
    // A fixed pattern has no hops (one level of each, so that it is not generated twice), no list of edges, no path.
    if pat == Some("fixed") {
        if g(LO).is_some_and(|l| l != "1") || g(HI).is_some_and(|h| h != "3") {
            return false;
        }
        if matches!(proj, Some("edges" | "len")) || filter == Some("pathlen") {
            return false;
        }
    }
    // The shortest path selectors read one variable-length step, from one node to another, with no minimum.
    if matches!(pat, Some("shortest" | "allshortest"))
        && (g(LO).is_some_and(|l| l != "1") || clause.is_some_and(|c| c != "match"))
    {
        return false;
    }
    if clause == Some("optional") && matches!(pat, Some("shortest" | "allshortest")) {
        return false;
    }
    // A count is one row: nothing to order or cut.
    if proj == Some("count")
        && (g(ORDER).is_some_and(|o| o != "none") || g(LIMIT).is_some_and(|l| l != "no"))
    {
        return false;
    }
    // A `SKIP` without an order picks rows that depend on the plan.
    if g(SKIP) == Some("1") && g(ORDER) == Some("none") {
        return false;
    }
    true
}

/// A greedy covering array: rows of levels such that every combination of `t` dimensions' levels that the grammar allows (and
/// that some allowed row contains) occurs in at least one row. Deterministic: the first uncovered combination is taken, the
/// other dimensions get the level that covers the most new combinations (the lowest on a tie), with backtracking where a
/// constraint forbids it. Returns the rows and the number of combinations that no allowed row could contain.
pub fn covering_array(t: usize) -> (Vec<Vec<usize>>, usize) {
    let d = DIMS.len();
    let subsets = subsets(d, t);
    let mut covered: BTreeSet<Vec<(u8, u8)>> = BTreeSet::new();
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut uncoverable = 0;
    for subset in &subsets {
        let sizes: Vec<usize> = subset.iter().map(|d| DIMS[*d].levels.len()).collect();
        let total: usize = sizes.iter().product();
        for index in 0..total {
            // The tuple of levels of this subset, by its index (the last dimension varies fastest).
            let mut tuple = vec![0usize; t];
            let mut rest = index;
            for i in (0..t).rev() {
                tuple[i] = rest % sizes[i];
                rest /= sizes[i];
            }
            let key: Vec<(u8, u8)> = subset
                .iter()
                .zip(&tuple)
                .map(|(d, l)| (*d as u8, *l as u8))
                .collect();
            if covered.contains(&key) {
                continue;
            }
            let mut p = vec![None; d];
            for (dim, l) in subset.iter().zip(&tuple) {
                p[*dim] = Some(*l);
            }
            match valid(&p)
                .then(|| complete(&p, &covered, &subsets))
                .flatten()
            {
                Some(row) => {
                    for s in &subsets {
                        covered.insert(s.iter().map(|d| (*d as u8, row[*d] as u8)).collect());
                    }
                    rows.push(row);
                }
                None => {
                    uncoverable += 1;
                    covered.insert(key);
                }
            }
        }
    }
    (rows, uncoverable)
}

/// Whether some allowed row has the levels of `p`.
pub fn completable(p: &[Option<usize>]) -> bool {
    valid(p) && complete(p, &BTreeSet::new(), &[]).is_some()
}

fn subsets(d: usize, t: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let mut cur: Vec<usize> = (0..t).collect();
    loop {
        out.push(cur.clone());
        let mut i = t;
        loop {
            if i == 0 {
                return out;
            }
            i -= 1;
            if cur[i] < d - (t - i) {
                break;
            }
            if i == 0 {
                return out;
            }
        }
        cur[i] += 1;
        for j in i + 1..t {
            cur[j] = cur[j - 1] + 1;
        }
    }
}

/// How many combinations of the subsets a level of `dim` would newly cover, given the dimensions assigned in `p`.
fn gain(
    p: &[Option<usize>],
    dim: usize,
    level: usize,
    covered: &BTreeSet<Vec<(u8, u8)>>,
    subsets: &[Vec<usize>],
) -> usize {
    let mut n = 0;
    for s in subsets {
        if !s.contains(&dim) {
            continue;
        }
        let mut key = Vec::with_capacity(s.len());
        let mut all = true;
        for d in s {
            let l = if *d == dim { Some(level) } else { p[*d] };
            match l {
                Some(l) => key.push((*d as u8, l as u8)),
                None => {
                    all = false;
                    break;
                }
            }
        }
        if all && !covered.contains(&key) {
            n += 1;
        }
    }
    n
}

fn complete(
    start: &[Option<usize>],
    covered: &BTreeSet<Vec<(u8, u8)>>,
    subsets: &[Vec<usize>],
) -> Option<Vec<usize>> {
    fn go(
        p: &mut Vec<Option<usize>>,
        covered: &BTreeSet<Vec<(u8, u8)>>,
        subsets: &[Vec<usize>],
    ) -> bool {
        let Some(dim) = p.iter().position(|l| l.is_none()) else {
            return true;
        };
        let mut levels: Vec<(usize, usize)> = (0..DIMS[dim].levels.len())
            .map(|l| (gain(p, dim, l, covered, subsets), l))
            .collect();
        // The most new combinations first; the lowest level on a tie.
        levels.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, l) in levels {
            p[dim] = Some(l);
            if valid(p) && go(p, covered, subsets) {
                return true;
            }
        }
        p[dim] = None;
        false
    }
    let mut p = start.to_vec();
    if go(&mut p, covered, subsets) {
        Some(p.into_iter().map(|l| l.expect("assigned")).collect())
    } else {
        None
    }
}

/// How a case is spelled: the same case in an equivalent way (the metamorphic families of #500), or forced onto the path walk.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tweak {
    /// A condition on the list of edges is added, which keeps the path-by-path walk.
    pub force_walk: bool,
    /// The pattern is written from the other end: `(b)<-[..]-(a)` for `(a)-[..]->(b)`.
    pub reverse: bool,
    /// `*` and `*..k` for `*1..` and `*1..k`, and the other way round for a shortest path.
    pub short_star: bool,
    /// `AND 1 = 1` (or `WHERE 1 = 1`).
    pub extra_where: bool,
    /// The edge types in the other order.
    pub rev_types: bool,
    /// A count of `b` for a count of `b.id`.
    pub count_node: bool,
    /// The edges of a path as `relationships(p)` for `UNWIND r`.
    pub rels_via_path: bool,
    /// The ids of the edges as `UNWIND [x IN list | id(x)] AS w` for `UNWIND list AS e` (#768).
    pub ids_listed: bool,
    /// The list of edges named again before the `UNWIND`: `WITH list AS rs UNWIND rs AS e` (#768).
    pub list_renamed: bool,
    /// Without `SKIP` and `LIMIT`.
    pub no_limit: bool,
    /// The bound end of a shortest path as `WHERE b.id = 'n3'` instead of `{id: 'n3'}` (#429).
    pub end_in_where: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Case {
    pub lv: Vec<usize>,
}

impl Case {
    pub fn new(lv: Vec<usize>) -> Case {
        Case { lv }
    }

    /// A case from named levels; the dimensions not named take their first level.
    pub fn from_named(named: &[(String, String)]) -> Result<Case, String> {
        let mut lv = vec![0; DIMS.len()];
        for (dim, level) in named {
            let d = dim_index(dim).ok_or(format!("no dimension `{dim}`"))?;
            lv[d] = DIMS[d]
                .levels
                .iter()
                .position(|l| l == level)
                .ok_or(format!("dimension `{dim}` has no level `{level}`"))?;
        }
        let p: Vec<Option<usize>> = lv.iter().map(|l| Some(*l)).collect();
        if !valid(&p) {
            return Err("the combination is not one the grammar allows".to_string());
        }
        Ok(Case { lv })
    }

    pub fn get(&self, dim: usize) -> &'static str {
        DIMS[dim].levels[self.lv[dim]]
    }

    /// `dim=level dim=level ...`, the key the allow file matches against.
    pub fn key(&self) -> String {
        DIMS.iter()
            .enumerate()
            .map(|(d, dim)| format!("{}={}", dim.name, self.get(d)))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn lo(&self) -> u32 {
        self.get(LO).parse().expect("a number")
    }

    fn hi(&self) -> Option<u32> {
        self.get(HI).parse().ok()
    }

    fn types(&self) -> Vec<&'static str> {
        match self.get(TYPES) {
            "any" => vec![],
            "K" => vec!["K"],
            _ => vec!["K", "L"],
        }
    }

    fn limit(&self) -> Option<u32> {
        self.get(LIMIT).parse().ok()
    }

    fn skip(&self) -> u32 {
        self.get(SKIP).parse().unwrap_or(0)
    }

    /// The query text.
    pub fn query(&self, t: &Tweak) -> String {
        let pat = match (self.get(PAT), t.rels_via_path && self.get(PROJ) == "edges") {
            ("var", true) => "pathvar",
            (p, _) => p,
        };
        let shortest = matches!(pat, "shortest" | "allshortest");
        let has_p = matches!(pat, "pathvar") || shortest;
        let optional = self.get(CLAUSE) == "optional";
        let (la, ra) = match (self.get(DIR), t.reverse) {
            ("out", false) | ("in", true) => ("-", "->"),
            ("in", false) | ("out", true) => ("<-", "-"),
            _ => ("-", "-"),
        };
        let mut types = self.types();
        if t.rev_types {
            types.reverse();
        }
        let types = if types.is_empty() {
            String::new()
        } else {
            format!(":{}", types.join("|"))
        };
        let (lo, hi) = (self.lo(), self.hi());
        let hops = match pat {
            "fixed" => String::new(),
            _ if shortest => match (hi, t.short_star) {
                (Some(h), false) => format!("*..{h}"),
                (None, false) => "*".to_string(),
                (Some(h), true) => format!("*1..{h}"),
                (None, true) => "*1..".to_string(),
            },
            _ => match (hi, t.short_star && lo == 1) {
                (Some(h), false) => format!("*{lo}..{h}"),
                (None, false) => format!("*{lo}.."),
                (Some(h), true) => format!("*..{h}"),
                (None, true) => "*".to_string(),
            },
        };
        let rel_var = if shortest { "" } else { "r" };
        let edge_where = if self.get(FILTER) == "edgewhere" {
            " WHERE r.w > 0"
        } else {
            ""
        };
        let rel = format!("[{rel_var}{types}{edge_where}{hops}]");
        // A quantified relationship: `-[:K]->{1,3}`.
        let quantified = pat == "quantified";
        let rel = if quantified {
            format!("[{types}]")
        } else {
            rel
        };
        let quant = if quantified { "{1,3}" } else { "" };
        let node = |name: &str, kind: &str, label: &str, bound: &str, plain: bool| -> String {
            if plain {
                return format!("({name})");
            }
            match kind {
                "label" => format!("({name}:{label})"),
                "bound" if t.end_in_where && name == "b" && shortest => format!("({name})"),
                "bound" => format!("({name} {{id: '{bound}'}})"),
                _ => format!("({name})"),
            }
        };
        let (a, b) = (
            node("a", self.get(START), "A", "n1", optional),
            node("b", self.get(END), "B", "n3", false),
        );
        let inner = if t.reverse {
            format!("{b}{la}{rel}{ra}{quant}{a}")
        } else {
            format!("{a}{la}{rel}{ra}{quant}{b}")
        };
        let pattern = match pat {
            "pathvar" => format!("p = {inner}"),
            "shortest" => format!("p = shortestPath({inner})"),
            "allshortest" => format!("p = allShortestPaths({inner})"),
            _ => inner,
        };
        let list = if has_p { "relationships(p)" } else { "r" };
        let mut conds: Vec<String> = Vec::new();
        if t.end_in_where && shortest && self.get(END) == "bound" {
            conds.push("b.id = 'n3'".to_string());
        }
        match self.get(FILTER) {
            "prop" => conds.push("b.w >= 1".to_string()),
            "exists" => conds.push("EXISTS { MATCH (b)-[:K]->() }".to_string()),
            "notexists" => conds.push("NOT EXISTS { MATCH (b)<--() }".to_string()),
            "redundant" => conds.push("1 = 1".to_string()),
            "edgewhere" => {}
            "pathlen" => conds.push(if has_p {
                "length(p) >= 1".to_string()
            } else {
                "size(r) >= 1".to_string()
            }),
            _ => {}
        }
        if t.extra_where {
            conds.push("1 = 1".to_string());
        }
        if t.force_walk && matches!(pat, "var" | "pathvar") {
            conds.push("size(r) >= 0".to_string());
        }
        let wh = if conds.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conds.join(" AND "))
        };
        let carried = if has_p { "a, b, p" } else { "a, b, r" };
        let head = match self.get(CLAUSE) {
            "with" => format!("MATCH {pattern}{wh} WITH {carried}"),
            "optional" => format!(
                "MATCH {} OPTIONAL MATCH {pattern}{wh}",
                node("a", self.get(START), "A", "n1", false)
            ),
            _ => format!("MATCH {pattern}{wh}"),
        };
        let distinct = if self.get(DISTINCT) == "yes" {
            "DISTINCT "
        } else {
            ""
        };
        let desc = if self.get(ORDER) == "desc" {
            " DESC"
        } else {
            ""
        };
        let order = |cols: &[&str]| -> String {
            if self.get(ORDER) == "none" {
                String::new()
            } else {
                format!(
                    " ORDER BY {}",
                    cols.iter()
                        .map(|c| format!("{c}{desc}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        };
        let b_expr = if t.count_node { "b" } else { "b.id" };
        let ret = match self.get(PROJ) {
            "ids" => format!("RETURN {distinct}b.id AS v{}", order(&["v"])),
            "pairs" => format!(
                "RETURN {distinct}a.id AS s, b.id AS v{}",
                order(&["s", "v"])
            ),
            "count" => {
                if self.get(DISTINCT) == "yes" {
                    format!("RETURN count(DISTINCT {b_expr}) AS n")
                } else {
                    "RETURN count(*) AS n".to_string()
                }
            }
            "countby" => format!(
                "RETURN a.id AS s, count({distinct}{b_expr}) AS n{}",
                order(&["s"])
            ),
            "reach" => format!(
                "RETURN a.id AS s, collect({distinct}b.id) AS l, count({distinct}b.id) AS n{}",
                order(&["s"])
            ),
            "edges" if t.ids_listed => format!(
                "UNWIND [x IN {list} | id(x)] AS w RETURN {distinct}w AS v{}",
                order(&["v"])
            ),
            "edges" if t.list_renamed => format!(
                "WITH {list} AS rs UNWIND rs AS e RETURN {distinct}e.id AS v{}",
                order(&["v"])
            ),
            "edges" => format!(
                "UNWIND {list} AS e RETURN {distinct}e.id AS v{}",
                order(&["v"])
            ),
            _ => format!(
                "RETURN {distinct}{} AS v{}",
                if has_p { "length(p)" } else { "size(r)" },
                order(&["v"])
            ),
        };
        let mut tail = String::new();
        if !t.no_limit {
            if self.skip() > 0 {
                tail.push_str(&format!(" SKIP {}", self.skip()));
            }
            if let Some(k) = self.limit() {
                tail.push_str(&format!(" LIMIT {k}"));
            }
        }
        format!("{head} {ret}{tail}")
    }

    /// The case as data for the oracle, which reads it with no Cypher in sight.
    pub fn spec(&self) -> Json {
        json!({
            "pat": self.get(PAT),
            "dir": self.get(DIR),
            "types": self.types(),
            "start": self.get(START),
            "end": self.get(END),
            "filter": self.get(FILTER),
            "clause": self.get(CLAUSE),
            "proj": self.get(PROJ),
            "distinct": self.get(DISTINCT) == "yes",
            "order": self.get(ORDER),
            "skip": self.skip(),
            "limit": self.limit(),
            "lo": self.lo(),
            "hi": self.hi(),
        })
    }

    /// Whether the rows of the query are in a fixed order, or a multiset.
    pub fn ordered(&self) -> bool {
        self.get(ORDER) != "none"
    }

    /// Whether a `LIMIT` cuts rows in an order the plan decides.
    pub fn cut_without_order(&self) -> bool {
        self.limit().is_some() && !self.ordered()
    }

    /// Whether the case reads a list `r` that a condition can keep on the walk.
    pub fn can_force_walk(&self) -> bool {
        matches!(self.get(PAT), "var" | "pathvar")
    }
}
