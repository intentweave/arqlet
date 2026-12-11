//! The plan IR (provisional, ADR 0021 item 2): what the front end lowers a query into and the executor runs.
//!
//! A plan is a list of operations over rows. A row is a vector of values, one per slot; a variable of the query is a slot.
//! The IR knows no parser: another front end could produce it.

use crate::store::Direction;
use crate::value::Value;

/// The position of a variable (or of a computed column) in a row.
pub type Slot = usize;

/// A query lowered: the operations in order, how many slots a row has, and the columns of the answer in the order the
/// query names them.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub slots: usize,
    pub ops: Vec<Op>,
    pub columns: Vec<Column>,
}

/// A column of the answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub slot: Slot,
}

/// One step of a plan. Every operation turns the rows it gets into the rows it hands on.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// `MATCH (n:Label {key: value})` for a variable not bound yet: for every row, one row per node that has the label and
    /// the properties, with the node in `slot`.
    ScanNodes {
        slot: Slot,
        label: Option<String>,
        props: Vec<(String, Expr)>,
    },
    /// The same pattern for a variable that is bound already: keeps the rows whose node has the label and the properties.
    CheckNode {
        slot: Slot,
        label: Option<String>,
        props: Vec<(String, Expr)>,
    },
    /// A relationship of a pattern: from the node in `from`, one row per edge that fits.
    Expand(Expand),
    /// `shortestPath((a)-[:T*..n]->(b))` and `allShortestPaths(...)` (provisional, #427). See [`Shortest`].
    Shortest(Shortest),
    /// `OPTIONAL MATCH`: runs the operations on every row; a row for which they give nothing stays once, with what they
    /// would have bound left null.
    Optional(Vec<Op>),
    /// `WHERE`: keeps the rows for which the expression is true (not false, not null).
    Filter(Expr),
    /// `UNWIND`: one row per element of the list.
    Unwind { expr: Expr, slot: Slot },
    /// `WITH` and `RETURN` without aggregation: computes the items into their slots. The rows keep their other slots, so
    /// that an `ORDER BY` after it can still name what the projection left out.
    Project {
        items: Vec<(Expr, Slot)>,
        distinct: bool,
    },
    /// `WITH` and `RETURN` with aggregation: one row per distinct value of the keys, holding only the keys and the
    /// aggregates.
    Aggregate {
        keys: Vec<(Expr, Slot)>,
        aggregates: Vec<Aggregate>,
    },
    /// `RETURN DISTINCT`: keeps the first row of each distinct combination of the values in these slots.
    Distinct(Vec<Slot>),
    /// `ORDER BY`: a stable sort.
    Sort(Vec<SortKey>),
    /// `SKIP`.
    Skip(Expr),
    /// `LIMIT`.
    Limit(Expr),
    /// `UNION` and `UNION ALL`: the whole query. Runs every branch, a plan of its own with its own slots, and hands on the
    /// columns of their rows, the branches in the order written: column `i` of a branch goes into slot `i`. With
    /// `distinct`, a row equal to an earlier one is left out. The rows it gets are ignored.
    Union { branches: Vec<Plan>, distinct: bool },
}

/// One relationship of a pattern, `(from)-[rel:TYPE {key: value}]->(to)`.
///
/// For every row it takes the edges of the node in `from` in `direction`, keeps those of one of `types` (any type when
/// empty) that have `props`, and are not one of the edges already in `distinct_from` (a relationship is used once within
/// the pattern of one `MATCH`), and whose other end is the node in `to` when `to_bound`, or else has `to_label` and
/// `to_props` and is bound to `to`. The edge goes into `rel`.
#[derive(Clone, Debug, PartialEq)]
pub struct Expand {
    pub from: Slot,
    pub rel: Slot,
    pub to: Slot,
    pub direction: Direction,
    pub types: Vec<String>,
    pub props: Vec<(String, Expr)>,
    pub to_bound: bool,
    /// The variable in `rel` is bound already: only the edge (or, with `hops`, the list of edges) it holds fits.
    pub rel_bound: bool,
    pub to_label: Option<String>,
    pub to_props: Vec<(String, Expr)>,
    pub distinct_from: Vec<Slot>,
    /// `None` for one hop. `Some((min, max))` for `*min..max` (`max` `None` is unbounded, capped by the limits): `rel`
    /// then holds the list of the edges of the path, and no edge is used twice within a path.
    pub hops: Option<(u32, Option<u32>)>,
}

/// `shortestPath((from)-[rel:T {k: v}*min..max]->(to))` (`all: false`) and `allShortestPaths(...)` (`all: true`), provisional
/// (#427). `expand` describes the relationship as for a variable-length [`Expand`] (`hops` is `Some((min, max))` with `min`
/// 0 or 1; `rel_bound` is false and `distinct_from` empty).
///
/// For every row it runs a breadth-first search from the node in `from` over the edges that fit (types, direction,
/// properties), with a parent pointer per node (all parents of the same level for `all`). With `to_bound` (the end node
/// is in `to` already) it stops at the level that reaches that node. The row is kept once per path found, with the list
/// of its edges, from `from` to `to`, in `rel`: one path (the first by edge order) or all of the minimal length (see the
/// order in the ADR 0021 addendum). No path, no row. `from` equal to `to` gives the path of no edges when `min` is 0, and
/// no row otherwise.
///
/// Without `to_bound` (a free end node, #411) the one search runs over everything the start reaches, and the rows are those
/// of one search per pair: for every node reached that has `to_label` and `to_props` (and for the start itself when `min`
/// is 0), the paths to it, with the node in `to`; the nodes in the order the search finds them, the start first.
#[derive(Clone, Debug, PartialEq)]
pub struct Shortest {
    pub expand: Expand,
    pub all: bool,
    /// Path predicates of the `WHERE` of the pattern that the search applies itself (provisional, #518); `None` when the
    /// query has none that it can use. See [`ShortestWhere`].
    pub filter: Option<ShortestWhere>,
}

/// The conjuncts of the `WHERE` of a `shortestPath` or `allShortestPaths` pattern, in the forms the search can use
/// (provisional, #518). The `WHERE` itself stays in the plan as a filter after the search, so a conjunct used here can only
/// remove rows the filter would remove anyway.
///
/// - `edges` and `nodes`: from `all(r IN relationships(p) WHERE pred)` and `none(...)` (and the same over `nodes(p)`) with a
///   `pred` that reads nothing but its own variable (`slot`) and constants. An edge (a node) may be on the path only when
///   `pred` is `true` for it (`all`) or `false` for it (`none`); the search looks at no other, so it finds the shortest
///   path *among the paths that pass*, as Neo4j does, and not the shortest one of all that may then fail. The start
///   node and the end node are nodes of the path and are tested too.
/// - `accept`: the other conjuncts that read the path (`length(p)`, `any(...)`, `single(...)`, an index into `nodes(p)`).
///   They cannot be tested per element. For `shortestPath` the search goes through the shortest paths in the documented
///   order and keeps the first that `accept` is `true` for (`path` is where the path value is put for it); for
///   `allShortestPaths` the filter after the search is the same thing and `accept` is not used.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortestWhere {
    /// `(slot of the variable, predicate, the value it must have)`.
    pub edges: Vec<(Slot, Expr, bool)>,
    pub nodes: Vec<(Slot, Expr, bool)>,
    pub accept: Vec<Expr>,
    /// The slot of the path variable and the expression that builds it from the row (`pathOf`).
    pub path: Option<(Slot, Expr)>,
}

/// One key of an `ORDER BY`.
#[derive(Clone, Debug, PartialEq)]
pub struct SortKey {
    pub expr: Expr,
    pub descending: bool,
}

/// An aggregate function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggFunc {
    Count,
    Sum,
    Min,
    Max,
    Avg,
    Collect,
}

/// One aggregate of an aggregation. `arg` is `None` for `count(*)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Aggregate {
    pub func: AggFunc,
    pub arg: Option<Expr>,
    pub distinct: bool,
    pub slot: Slot,
}

/// An expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Literal(Value),
    /// `$name`.
    Param(String),
    Slot(Slot),
    /// `base.key`.
    Property(Box<Expr>, String),
    List(Vec<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// A chain of comparisons, `a < b <= c`: every link has to hold.
    Compare(Box<Expr>, Vec<(CmpOp, Expr)>),
    /// `x IS NULL` (`negated: false`) and `x IS NOT NULL` (`negated: true`).
    IsNull(Box<Expr>, bool),
    /// `x IN list`.
    In(Box<Expr>, Box<Expr>),
    /// `n:Label`.
    HasLabel(Box<Expr>, String),
    Case {
        scrutinee: Option<Box<Expr>>,
        alternatives: Vec<(Expr, Expr)>,
        default: Option<Box<Expr>>,
    },
    /// A scalar function with its arguments, as many as [`Function::arity`] allows.
    Call(Function, Vec<Expr>),
    /// `{key: value, …}`; every key once.
    Map(Vec<(String, Expr)>),
    /// `base[index]`: an item of a list (from the end when negative), the value of a key of a map, or a property of a
    /// node or relationship.
    Index(Box<Expr>, Box<Expr>),
    /// `list[from..to]`: `from` included, `to` not; either may be left out and negative counts from the end.
    Slice(Box<Expr>, Option<Box<Expr>>, Option<Box<Expr>>),
    /// `[x IN list WHERE filter | map]`: `slot` is `x`, which holds each item in turn and exists inside `filter` and
    /// `map` only.
    Comprehension {
        slot: Slot,
        list: Box<Expr>,
        filter: Option<Box<Expr>>,
        map: Option<Box<Expr>>,
    },
    /// `EXISTS { … }` and the pattern predicate `(a)-[:K]->()` (provisional, #313): true when the sub-plan gives at least
    /// one row for the current row, false otherwise, never null. See [`Exists`].
    Exists(Box<Exists>),
}

/// The sub-plan of an existence test. It runs on a row of its own (`plan.slots` slots, all null) into which the slots of
/// `imports` are copied from the row under test, `(slot of the outer row, slot of the sub-plan)`: the variables of the
/// outer query the sub-plan reads. It stops at the first row it can produce. `plan.columns` is empty. A null import
/// matches nothing (a pattern cannot start at, or end at, null).
#[derive(Clone, Debug, PartialEq)]
pub struct Exists {
    pub plan: Plan,
    pub imports: Vec<(Slot, Slot)>,
}

/// A scalar function (ADR 0021, "The function table").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    /// `id(x)` and `elementId(x)`: the store's property `id` of a node or relationship.
    Id,
    /// `type(r)`.
    Type,
    /// `labels(n)`: the list of the node's one label.
    Labels,
    /// `startNode(r)`: the node the relationship starts at, as stored (the pattern's direction does not matter); null for null
    /// (provisional, #576).
    StartNode,
    /// `endNode(r)`: the node the relationship ends at, as stored; null for null (provisional, #576).
    EndNode,
    /// `size(x)`: the characters of a string, the items of a list.
    Size,
    /// `coalesce(a, …)`: the first argument that is not null; those after it are not evaluated.
    Coalesce,
    ToString,
    ToUpper,
    ToLower,
    Trim,
    LTrim,
    RTrim,
    Replace,
    Substring,
    Left,
    Right,
    Split,
    /// `reverse(x)`: of a string or a list.
    Reverse,
    /// `nodes(p)`: the nodes of a path, as a list (provisional, #427).
    Nodes,
    /// `relationships(p)` and `rels(p)`: the edges of a path, as a list (provisional, #427).
    Relationships,
    /// `length(p)`: the number of edges of a path (provisional, #427).
    Length,
    /// Internal, the value of a path variable: `(start node, edge or list of edges, reversed)` builds the path that starts
    /// at the node and takes the edges, reversed when the pattern was walked from its right end. Null when the node or the
    /// edges are null. Not a function of the language (no name resolves to it).
    PathOf,
    /// Internal, `all(x IN list WHERE pred)`: the argument is the list of the values of `pred` for the items (a boolean or
    /// null each); the result is the openCypher three-valued answer (null for a null list; see `quantify` in the
    /// executor). Not reachable by name: the lowering builds it from the list predicate (#518).
    AllOf,
    /// Internal, `any(x IN list WHERE pred)`, as [`Function::AllOf`].
    AnyOf,
    /// Internal, `none(x IN list WHERE pred)`, as [`Function::AllOf`].
    NoneOf,
    /// Internal, `single(x IN list WHERE pred)`, as [`Function::AllOf`].
    SingleOf,
}

impl Function {
    /// The name in messages, as openCypher writes it (names are matched without regard to case).
    pub const fn name(self) -> &'static str {
        match self {
            Function::Id => "id",
            Function::Type => "type",
            Function::Labels => "labels",
            Function::StartNode => "startNode",
            Function::EndNode => "endNode",
            Function::Size => "size",
            Function::Coalesce => "coalesce",
            Function::ToString => "toString",
            Function::ToUpper => "toUpper",
            Function::ToLower => "toLower",
            Function::Trim => "trim",
            Function::LTrim => "ltrim",
            Function::RTrim => "rtrim",
            Function::Replace => "replace",
            Function::Substring => "substring",
            Function::Left => "left",
            Function::Right => "right",
            Function::Split => "split",
            Function::Reverse => "reverse",
            Function::Nodes => "nodes",
            Function::Relationships => "relationships",
            Function::Length => "length",
            Function::PathOf => "pathOf",
            Function::AllOf => "all",
            Function::AnyOf => "any",
            Function::NoneOf => "none",
            Function::SingleOf => "single",
        }
    }

    /// The fewest and the most arguments it takes.
    pub const fn arity(self) -> (usize, usize) {
        match self {
            Function::Coalesce => (1, usize::MAX),
            Function::Replace => (3, 3),
            Function::Substring => (2, 3),
            Function::Trim | Function::LTrim | Function::RTrim => (1, 2),
            Function::Left | Function::Right | Function::Split => (2, 2),
            Function::PathOf => (3, 3),
            _ => (1, 1),
        }
    }
}

impl Expr {
    /// Calls `f` on every expression directly inside this one (read only; the order is that of `for_each_child_mut`).
    pub fn for_each_child(&self, f: &mut dyn FnMut(&Expr)) {
        match self {
            Expr::Literal(_) | Expr::Param(_) | Expr::Slot(_) | Expr::Exists(_) => {}
            Expr::Property(x, _)
            | Expr::Not(x)
            | Expr::Neg(x)
            | Expr::IsNull(x, _)
            | Expr::HasLabel(x, _) => f(x),
            Expr::List(items) | Expr::Call(_, items) => items.iter().for_each(f),
            Expr::Binary(_, a, b) | Expr::In(a, b) | Expr::Index(a, b) => {
                f(a);
                f(b);
            }
            Expr::Map(entries) => entries.iter().for_each(|(_, value)| f(value)),
            Expr::Slice(list, from, to) => {
                f(list);
                from.iter().chain(to.iter()).for_each(|x| f(x));
            }
            Expr::Comprehension {
                list, filter, map, ..
            } => {
                f(list);
                filter.iter().chain(map.iter()).for_each(|x| f(x));
            }
            Expr::Compare(left, chain) => {
                f(left);
                chain.iter().for_each(|(_, right)| f(right));
            }
            Expr::Case {
                scrutinee,
                alternatives,
                default,
            } => {
                scrutinee.iter().for_each(|x| f(x));
                for (when, then) in alternatives {
                    f(when);
                    f(then);
                }
                default.iter().for_each(|x| f(x));
            }
        }
    }

    /// Calls `f` on every expression directly inside this one.
    pub fn for_each_child_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        match self {
            Expr::Literal(_) | Expr::Param(_) | Expr::Slot(_) | Expr::Exists(_) => {}
            Expr::Property(x, _)
            | Expr::Not(x)
            | Expr::Neg(x)
            | Expr::IsNull(x, _)
            | Expr::HasLabel(x, _) => f(x),
            Expr::List(items) | Expr::Call(_, items) => items.iter_mut().for_each(f),
            Expr::Binary(_, a, b) | Expr::In(a, b) => {
                f(a);
                f(b);
            }
            Expr::Map(entries) => entries.iter_mut().for_each(|(_, value)| f(value)),
            Expr::Index(a, b) => {
                f(a);
                f(b);
            }
            Expr::Slice(list, from, to) => {
                f(list);
                if let Some(x) = from {
                    f(x);
                }
                if let Some(x) = to {
                    f(x);
                }
            }
            Expr::Comprehension {
                list, filter, map, ..
            } => {
                f(list);
                if let Some(x) = filter {
                    f(x);
                }
                if let Some(x) = map {
                    f(x);
                }
            }
            Expr::Compare(left, chain) => {
                f(left);
                chain.iter_mut().for_each(|(_, right)| f(right));
            }
            Expr::Case {
                scrutinee,
                alternatives,
                default,
            } => {
                if let Some(s) = scrutinee {
                    f(s);
                }
                for (when, then) in alternatives {
                    f(when);
                    f(then);
                }
                if let Some(d) = default {
                    f(d);
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    And,
    Or,
    Xor,
    StartsWith,
    EndsWith,
    Contains,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}
