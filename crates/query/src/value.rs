//! Values and identities (provisional).

/// A node of a store: an index into the store's fixed node order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

/// An edge of a store: an index into the store's fixed edge order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EdgeId(pub u32);

/// A value a query computes or a store holds. Integers are `i64`, floats `f64`; a node or an edge is its identity.
///
/// `PartialEq` is the structural equality of Rust (for tests); the equality of Cypher, with `null` and with integers
/// against floats, is `exec`'s.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    List(Vec<Value>),
    /// Keys in their order as strings.
    Map(std::collections::BTreeMap<String, Value>),
    Node(NodeId),
    Edge(EdgeId),
    /// A path (provisional, #427). Boxed so that a `Value` stays as small as a `String` or a `Vec`: rows hold millions of
    /// values, and two inline vectors made every one of them 56 bytes instead of 32.
    Path(Box<Path>),
}

/// The nodes a path visits and the edges it takes, `nodes.len() == edges.len() + 1` (provisional, #427).
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub nodes: Vec<NodeId>,
    pub edges: Vec<EdgeId>,
}

impl Value {
    /// A path value from its nodes and edges.
    pub fn path(nodes: Vec<NodeId>, edges: Vec<EdgeId>) -> Value {
        Value::Path(Box::new(Path { nodes, edges }))
    }
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// The name of the kind of value, for messages.
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Int(_) => "integer",
            Value::Float(_) => "float",
            Value::String(_) => "string",
            Value::List(_) => "list",
            Value::Map(_) => "map",
            Value::Node(_) => "node",
            Value::Edge(_) => "relationship",
            Value::Path(_) => "path",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Value;

    #[test]
    fn a_value_is_no_larger_than_a_string_and_its_tag() {
        // Rows hold millions of values while a walk runs to its budget; a larger value multiplies its memory (#427: an
        // inline path made the walk tests of `exec` take 7.7 GB each and the CI runner shut down).
        assert!(std::mem::size_of::<Value>() <= 32);
    }
}
