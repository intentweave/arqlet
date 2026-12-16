//! #753 (ADR 0049 addendum, provisional): a lens grouping step `{by: "query", query}` whose rows (`member`, `group`) assign members to
//! groups. Acceptance criteria 1 to 8 of the issue, as requests and answers through `dispatch` (stateless) and through a session.
//! The expected groups come from the independent oracle (`examples/lens/oracle.py`, which states the rows of each query itself and
//! never runs the engine); the refusals of the query layer are compared with the message the operation `query` gives for the same text.
//! The lens reads the nodes' model fields and the content's properties (a session's, or the request's `content`).
#![cfg_attr(not(feature = "query"), allow(dead_code, unused_imports))]
use crate::lens_render::{
    assert_resolved_like_the_oracle, call, nodes, open, open_request, people,
};
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

const ROWS: &str =
    "MATCH (p)-[:worksAt]->(o) RETURN p AS member, o.label AS group ORDER BY p.id, o.id";

fn lens_of(query: &str) -> Value {
    json!({"grouping": [{"by": "query", "query": query}], "render": {"strategy": "layered", "as": "containers"}})
}

fn ask(query: &str) -> Value {
    call(json!({"op": "lens", "graph": people(), "lens": lens_of(query)}))
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    let a: Value = serde_json::from_str(&s.run(
        &json!({"op": "import", "graph": people(), "limit": 100, "layout": "defer"}).to_string(),
    ))
    .unwrap();
    assert_eq!(a["ok"], json!(true), "{a}");
    s
}

fn run(s: &mut EngineSession, request: Value) -> Value {
    serde_json::from_str(&s.run(&request.to_string())).unwrap()
}

#[cfg(feature = "query")]
mod with_the_feature {
    use super::*;

    #[test]
    fn criterion_1_the_groups_are_the_oracles_rendered_layered() {
        for name in [
            "queryByWorkplaceName",
            "queryByWorkplaceNode",
            "queryThenKind",
        ] {
            let answer = open(name);
            assert_resolved_like_the_oracle(&answer, name);
        }
        // Node groups are the same boxes as the grouping by the relation (an independent route to the same drawing).
        let by_query = open("queryByWorkplaceNode");
        let by_relation = open("byInstitution");
        assert_eq!(by_query["groups"], by_relation["groups"]);
        assert_eq!(by_query["references"], by_relation["references"]);
    }

    #[test]
    fn criterion_2_a_member_in_two_rows_has_one_primary_place_and_one_reference() {
        let answer = open("queryByWorkplaceName");
        let p1 = nodes(&answer).iter().find(|n| n["id"] == "p1").unwrap();
        assert_eq!(p1["parentId"], json!("query:Acme Lab"), "the first row");
        assert_eq!(answer["references"].as_array().unwrap().len(), 2);
        assert_eq!(answer["references"][0]["of"], json!("p1"));
        // The host controls the primary place with ORDER BY: the other order makes the other row first.
        let desc = open("queryByWorkplaceNameDesc");
        assert_resolved_like_the_oracle(&desc, "queryByWorkplaceNameDesc");
        let p1 = nodes(&desc).iter().find(|n| n["id"] == "p1").unwrap();
        assert_eq!(p1["parentId"], json!("query:Beta University"));
        // Without ORDER BY the order is the query layer's own, and it is the same on every run and for any thread count.
        let plain = "MATCH (p)-[:worksAt]->(o) RETURN p AS member, o.label AS group";
        let first = ask(plain);
        assert_eq!(first["ok"], json!(true), "{first}");
        for threads in [1, 2, 4] {
            let again = call(
                json!({"op": "lens", "graph": people(), "lens": lens_of(plain), "threads": threads}),
            );
            assert_eq!(again["scene"], first["scene"], "threads {threads}");
            assert_eq!(again["references"], first["references"]);
        }
    }

    #[test]
    fn the_query_reads_the_properties_of_the_content_as_the_operation_query_does() {
        // `o.name` of the issue: the request's `content` (stateless) and the session's content give the oracle's groups.
        let name = "queryByWorkplaceProperty";
        let mut request = open_request(name);
        request["content"] = crate::lens_render::expected(name)["content"].clone();
        let answer = call(request.clone());
        assert_eq!(answer["ok"], json!(true), "{answer}");
        assert_resolved_like_the_oracle(&answer, name);
        let mut s = session();
        let set = run(
            &mut s,
            json!({"op": "payload", "set": request["content"].clone()}),
        );
        assert_eq!(set["ok"], json!(true), "{set}");
        let in_session = run(
            &mut s,
            json!({"op": "lens", "lens": request["lens"].clone()}),
        );
        assert_eq!(in_session["ok"], json!(true), "{in_session}");
        assert_resolved_like_the_oracle(&in_session, name);
        assert_eq!(in_session["scene"], answer["scene"]);
        // Without the content the property is null: the group is refused, naming the column.
        let e = call(open_request(name));
        assert!(e["error"].as_str().unwrap().contains("group"), "{e}");
    }

    #[test]
    fn a_lens_without_a_query_step_ignores_the_content_key_as_before() {
        // A content shape the operation query refuses (a key of the model itself) is no business of a lens that does not query.
        let mut plain = open_request("byInstitution");
        let want = call(plain.clone());
        plain["content"] = json!({"nodes": {"p1": {"id": "x"}}});
        let got = call(plain);
        assert_eq!(got["ok"], json!(true), "{got}");
        assert_eq!(got["scene"], want["scene"]);
        // With a query step the same content is refused.
        let mut asked = open_request("queryByWorkplaceName");
        asked["content"] = json!({"nodes": {"p1": {"id": "x"}}});
        assert_eq!(call(asked)["ok"], json!(false));
    }

    #[test]
    fn content_that_is_not_fully_loaded_is_a_refusal_never_a_null() {
        let name = "queryByWorkplaceProperty";
        let mut request = open_request(name);
        let nodes = crate::lens_render::expected(name)["content"]["nodes"].clone();
        // Only one institution has its name: the others are not loaded, and are no nulls.
        request["content"] = json!({"nodes": {"i1": nodes["i1"].clone()}, "loaded": {}});
        let e = call(request.clone());
        assert_eq!(e["ok"], json!(false), "{e}");
        assert!(e["error"].as_str().unwrap().contains("not loaded"), "{e}");
        // Complete content is read as it is.
        request["content"] = json!({"nodes": nodes, "loaded": {"complete": true}});
        let ok = call(request);
        assert_eq!(ok["ok"], json!(true), "{ok}");
        assert_resolved_like_the_oracle(&ok, name);
    }

    #[test]
    fn a_text_group_may_not_take_the_id_of_a_group_node() {
        let graph = json!({"nodes": [
            {"id": "p", "kind": "person", "label": "P"},
            {"id": "query:Acme", "kind": "org", "label": "Acme"}],
            "edges": [{"id": "w", "kind": "worksAt", "source": "p", "target": "query:Acme"}]});
        let query = "MATCH (p)-[:worksAt]->(o) RETURN p AS member, o AS group UNION MATCH (p)-[:worksAt]->(o) RETURN p AS member, o.label AS group";
        let e = call(json!({"op": "lens", "graph": graph, "lens": lens_of(query)}));
        assert_eq!(e["ok"], json!(false), "{e}");
        assert!(
            e["error"]
                .as_str()
                .unwrap()
                .contains("has the id of the node query:Acme"),
            "{e}"
        );
    }

    #[test]
    fn the_model_fields_the_query_reads_stay_inside_the_lens() {
        // The parent of a kept node is filtered out: its id must not leak as a group.
        let graph = json!({"nodes": [
            {"id": "pk", "kind": "package", "label": "pk"},
            {"id": "a", "kind": "fn", "label": "a", "parentId": "pk"}], "edges": []});
        let lens = json!({"grouping": [{"by": "query", "query": "MATCH (n) RETURN n AS member, n.parentId AS group"}],
            "filter": {"nodeKinds": ["package"]}, "render": {"strategy": "layered", "as": "containers"}});
        let e = call(json!({"op": "lens", "graph": graph, "lens": lens}));
        assert_eq!(e["ok"], json!(false), "{e}");
        assert!(e["error"].as_str().unwrap().contains("group"), "{e}");
        assert!(!e.to_string().contains("pk\\\""), "{e}");
    }

    #[test]
    fn criterion_3_the_columns_member_and_group_are_required_and_member_is_a_node() {
        let e = ask("MATCH (p)-[:worksAt]->(o) RETURN p AS member, o.label AS name");
        assert_eq!(e["ok"], json!(false));
        assert!(e["error"].as_str().unwrap().contains("group"), "{e}");
        let e = ask("MATCH (p)-[:worksAt]->(o) RETURN p AS who, o.label AS group");
        assert!(e["error"].as_str().unwrap().contains("member"), "{e}");
        let e = ask("MATCH (p)-[:worksAt]->(o) RETURN p.label AS member, o.label AS group");
        let text = e["error"].as_str().unwrap();
        assert!(text.contains("member") && text.contains("node"), "{e}");
        // A group that is neither a string nor a node.
        let e = ask("MATCH (p)-[:worksAt]->(o) RETURN p AS member, 7 AS group");
        assert!(e["error"].as_str().unwrap().contains("group"), "{e}");
        let e = ask("MATCH (p)-[:worksAt]->(o) RETURN p AS member, null AS group");
        assert!(e["error"].as_str().unwrap().contains("group"), "{e}");
    }

    #[test]
    fn criterion_4_writes_limits_and_syntax_errors_are_refused_with_the_query_layers_message() {
        let mut s = session();
        for query in [
            "CREATE (n:x) RETURN n AS member, n AS group",
            "MATCH (p) SET p.x = 1 RETURN p AS member, p AS group",
            "MATCH (a),(b),(c),(d),(e),(f),(g) RETURN a AS member, b AS group",
            "MATCH (p RETURN p AS member",
        ] {
            let alone = ask(query);
            assert_eq!(alone["ok"], json!(false), "{query}");
            // The message of the operation `query` on the same text is part of the refusal.
            let direct = run(&mut s, json!({"op": "query", "query": query}));
            let direct = match direct["error"].as_str() {
                Some(text) => text.to_string(),
                None => panic!("the query operation accepts {query}: {direct}"),
            };
            assert!(
                alone["error"].as_str().unwrap().contains(&direct),
                "{query}: {} vs {direct}",
                alone["error"]
            );
        }
        // Nothing is applied: a session whose lens request was refused has no lens view and keeps its revision.
        let count = "MATCH (n) RETURN count(n) AS n";
        let before = run(&mut s, json!({"op": "query", "query": count}));
        let e = run(
            &mut s,
            json!({"op": "lens", "lens": lens_of("CREATE (n:x) RETURN n AS member, n AS group")}),
        );
        assert_eq!(e["ok"], json!(false));
        let after = run(&mut s, json!({"op": "query", "query": count}));
        assert_eq!(before["rows"], after["rows"]);
        assert_eq!(before["contentRevision"], after["contentRevision"]);
        let e = run(&mut s, json!({"op": "lens", "toggle": "i1"}));
        assert!(e["error"].as_str().unwrap().contains("No lens view"), "{e}");
    }

    #[test]
    fn criterion_5_nested_steps_give_group_slash_group_ids() {
        let answer = open("queryThenKind");
        let ids: Vec<&str> = answer["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["id"].as_str().unwrap())
            .collect();
        assert!(ids.contains(&"query:Acme Lab/kind:person"), "{ids:?}");
        assert!(ids.contains(&"none:0/kind:person"), "{ids:?}");
        // The query may also be the inner step.
        let inner = call(json!({"op": "lens", "graph": people(), "lens": {
            "grouping": [{"by": "kind"}, {"by": "query", "query": ROWS}],
            "render": {"strategy": "layered", "as": "containers"}}}));
        assert_eq!(inner["ok"], json!(true), "{inner}");
        let p5 = nodes(&inner).iter().find(|n| n["id"] == "p5").unwrap();
        assert_eq!(p5["parentId"], json!("kind:person/query:Acme Lab"));
    }

    #[test]
    fn criterion_6_the_same_lens_again_answers_the_same_scene_and_keeps_every_box() {
        let first = open("queryByWorkplaceName");
        let again = open("queryByWorkplaceName");
        assert_eq!(first["scene"], again["scene"]);
        let mut s = session();
        let lens = open_request("queryByWorkplaceName")["lens"].clone();
        let one = run(&mut s, json!({"op": "lens", "lens": lens.clone()}));
        assert_eq!(one["ok"], json!(true), "{one}");
        assert_eq!(
            one["scene"], first["scene"],
            "a session draws what dispatch draws"
        );
        let two = run(
            &mut s,
            json!({"op": "lens", "lens": lens, "start": {"carry": true}}),
        );
        assert_eq!(two["ok"], json!(true), "{two}");
        assert_eq!(two["scene"], one["scene"]);
        assert_eq!(two["lensVersion"], one["lensVersion"]);
        let kept = two["kept"].as_array().expect("kept");
        assert_eq!(kept.len(), nodes(&one).len(), "every box kept");
        assert!(two["moved"].as_array().is_none_or(|m| m.is_empty()));
    }

    #[test]
    fn criterion_8_lenses_without_the_step_answer_as_before() {
        // The signature of a lens without the step is unchanged (a lens view of a session keeps its version), and its answer is the
        // oracle's, as in lens_render.rs: spot check two of them here, next to a lens with the step.
        for name in ["byInstitution", "byKindThenInstitution"] {
            assert_resolved_like_the_oracle(&open(name), name);
        }
    }

    #[test]
    fn a_step_with_other_keys_or_an_empty_query_is_refused() {
        let step = |s: Value| {
            call(
                json!({"op": "lens", "graph": people(), "lens": {"grouping": [s], "render": {"strategy": "layered", "as": "containers"}}}),
            )
        };
        let e = step(json!({"by": "query"}));
        assert!(e["error"].as_str().unwrap().contains("query"), "{e}");
        let e = step(json!({"by": "query", "query": ""}));
        assert!(e["error"].as_str().unwrap().contains("query"), "{e}");
        let e = step(json!({"by": "query", "query": ROWS, "limit": 3}));
        assert!(e["error"].as_str().unwrap().contains("by query"), "{e}");
        let e = step(json!({"by": "kind", "query": ROWS}));
        assert_eq!(e["ok"], json!(false), "{e}");
    }
}

#[cfg(not(feature = "query"))]
#[test]
fn criterion_7_without_the_cargo_feature_the_step_is_refused_naming_it() {
    let e = ask(ROWS);
    assert_eq!(e["ok"], json!(false));
    assert!(
        e["error"].as_str().unwrap().contains("feature `query`"),
        "{e}"
    );
}
