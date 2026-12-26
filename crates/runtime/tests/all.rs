//! All integration tests of the runtime in one test binary: one compile and one link after a change instead of one per
//! file, and the tests of all files run in parallel. Each file stays a module of its own (its `include_str!` paths are
//! relative to it). Run one file's tests with `cargo test -p arqlet-runtime --test all <module>::`.

#[path = "abstract_pipeline.rs"]
mod abstract_pipeline;
#[path = "aggregate_labels.rs"]
mod aggregate_labels;
#[path = "batch.rs"]
mod batch;
#[path = "binary_compact.rs"]
mod binary_compact;
#[path = "binary_decoded_size.rs"]
mod binary_decoded_size;
#[path = "binary_graph.rs"]
mod binary_graph;
#[path = "binary_load_compact.rs"]
mod binary_load_compact;
#[path = "binary_snapshot.rs"]
mod binary_snapshot;
#[path = "bookmark.rs"]
mod bookmark;
#[path = "bounded_import.rs"]
mod bounded_import;
#[path = "bulk_columns.rs"]
mod bulk_columns;
#[path = "bundled_edges.rs"]
mod bundled_edges;
#[path = "bus_line.rs"]
mod bus_line;
#[path = "bus_taps_clear.rs"]
mod bus_taps_clear;
#[path = "cancel_overhead_bench.rs"]
mod cancel_overhead_bench;
#[path = "carry_bus.rs"]
mod carry_bus;
#[path = "change_log.rs"]
mod change_log;
#[path = "change_marks.rs"]
mod change_marks;
#[path = "channels_by_demand.rs"]
mod channels_by_demand;
#[path = "circle_containers.rs"]
mod circle_containers;
#[path = "collapsed_host_ports.rs"]
mod collapsed_host_ports;
#[path = "columnar_payload_bench.rs"]
mod columnar_payload_bench;
#[path = "deep_tree.rs"]
mod deep_tree;
#[path = "dispatch_framed.rs"]
mod dispatch_framed;
#[path = "fixed_port_order.rs"]
mod fixed_port_order;
#[path = "frame_ports.rs"]
mod frame_ports;
#[path = "graph_view_query.rs"]
mod graph_view_query;
#[path = "import_order.rs"]
mod import_order;
#[path = "open_container.rs"]
mod open_container;
#[path = "port_bundles.rs"]
mod port_bundles;
#[path = "port_forwards.rs"]
mod port_forwards;
#[path = "port_order.rs"]
mod port_order;
#[path = "record_stream.rs"]
mod record_stream;
#[path = "removals_on_loaded_record.rs"]
mod removals_on_loaded_record;
#[path = "route_loops.rs"]
mod route_loops;
#[path = "session_frames.rs"]
mod session_frames;

#[path = "box_details.rs"]
mod box_details;
#[path = "build_checkpoint.rs"]
mod build_checkpoint;
#[path = "bundle_labels.rs"]
mod bundle_labels;
#[path = "call_graph.rs"]
mod call_graph;
#[path = "chunked_seal.rs"]
mod chunked_seal;
#[path = "column_import.rs"]
mod column_import;
#[path = "community_algorithm.rs"]
mod community_algorithm;
#[path = "community_groups.rs"]
mod community_groups;
#[path = "community_hubs.rs"]
mod community_hubs;
#[path = "compact_delta.rs"]
mod compact_delta;
#[path = "compact_paths.rs"]
mod compact_paths;
#[path = "compartments.rs"]
mod compartments;
#[path = "containers_straight.rs"]
mod containers_straight;
#[path = "content.rs"]
mod content;
#[path = "content_columns.rs"]
mod content_columns;
#[path = "copy_writes.rs"]
mod copy_writes;
#[path = "curation_labels.rs"]
mod curation_labels;
#[path = "curation_locks.rs"]
mod curation_locks;
#[path = "curation_reroute.rs"]
mod curation_reroute;
#[path = "cypher_graph.rs"]
mod cypher_graph;
#[path = "cypher_writes.rs"]
mod cypher_writes;
#[path = "cypher_writes_bench.rs"]
mod cypher_writes_bench;
#[path = "deferred_layout.rs"]
mod deferred_layout;
#[path = "demand.rs"]
mod demand;
#[path = "detail_second_gate.rs"]
mod detail_second_gate;
#[path = "detail_tiers.rs"]
mod detail_tiers;
#[path = "details.rs"]
mod details;
#[path = "directed_repair.rs"]
mod directed_repair;
#[path = "directions_first.rs"]
mod directions_first;
#[path = "division_clusters.rs"]
mod division_clusters;
#[path = "drag_region.rs"]
mod drag_region;
#[path = "edge_labels.rs"]
mod edge_labels;
#[path = "edge_seek_bench.rs"]
mod edge_seek_bench;
#[path = "edge_weights.rs"]
mod edge_weights;
#[path = "edges_budget.rs"]
mod edges_budget;
#[path = "elk.rs"]
mod elk;
#[path = "end_labels.rs"]
mod end_labels;
#[path = "engine_choice.rs"]
mod engine_choice;
#[path = "estimate.rs"]
mod estimate;
#[path = "estimate_counts.rs"]
mod estimate_counts;
#[path = "evict_patch_path.rs"]
mod evict_patch_path;
#[path = "explicit_constraints.rs"]
mod explicit_constraints;
#[path = "export_pending.rs"]
mod export_pending;
#[path = "filter.rs"]
mod filter;
#[path = "find.rs"]
mod find;
#[path = "fixed_blocks.rs"]
mod fixed_blocks;
#[path = "focus_set.rs"]
mod focus_set;
#[path = "fold.rs"]
mod fold;
#[path = "force_directed.rs"]
mod force_directed;
#[path = "geometry_update.rs"]
mod geometry_update;
#[path = "graph_diff.rs"]
mod graph_diff;
#[path = "graph_form.rs"]
mod graph_form;
#[path = "graph_patch.rs"]
mod graph_patch;
#[path = "graph_roundtrip.rs"]
mod graph_roundtrip;
#[path = "held_revisions.rs"]
mod held_revisions;
#[path = "hidden_rows.rs"]
mod hidden_rows;
#[path = "hidden_sizes.rs"]
mod hidden_sizes;
#[path = "holding.rs"]
mod holding;
#[path = "import_limit.rs"]
mod import_limit;
#[path = "import_stream.rs"]
mod import_stream;
#[path = "incremental_patch.rs"]
mod incremental_patch;
#[path = "index_config.rs"]
mod index_config;
#[path = "ingest_build.rs"]
mod ingest_build;
#[path = "interactive_continuation.rs"]
mod interactive_continuation;
#[path = "isolated_grid_from.rs"]
mod isolated_grid_from;
#[path = "join.rs"]
mod join;
#[path = "junction_detours.rs"]
mod junction_detours;
#[path = "lane_collapse.rs"]
mod lane_collapse;
#[path = "lanes.rs"]
mod lanes;
#[path = "layer_hints.rs"]
mod layer_hints;
#[path = "layered_construction.rs"]
mod layered_construction;
#[path = "layered_reveal.rs"]
mod layered_reveal;
#[path = "lens_bus.rs"]
mod lens_bus;
#[path = "lens_carry.rs"]
mod lens_carry;
#[path = "lens_expression.rs"]
mod lens_expression;
#[path = "lens_fields.rs"]
mod lens_fields;
#[path = "lens_parent_rows.rs"]
mod lens_parent_rows;
#[path = "lens_parent_rows_bench.rs"]
mod lens_parent_rows_bench;
#[path = "lens_partial.rs"]
mod lens_partial;
#[path = "lens_query.rs"]
mod lens_query;
#[path = "lens_render.rs"]
mod lens_render;
#[path = "lens_renderings.rs"]
mod lens_renderings;
#[path = "lens_retain.rs"]
mod lens_retain;
#[path = "lens_scene.rs"]
mod lens_scene;
#[path = "lens_share.rs"]
mod lens_share;
#[path = "lens_subgraph.rs"]
mod lens_subgraph;
#[path = "lens_union.rs"]
mod lens_union;
#[path = "lens_views.rs"]
mod lens_views;
#[path = "level_budget.rs"]
mod level_budget;
#[path = "local_edit_large.rs"]
mod local_edit_large;
#[path = "local_patch.rs"]
mod local_patch;
#[path = "local_patch_plain.rs"]
mod local_patch_plain;
#[path = "local_toggle.rs"]
mod local_toggle;
#[path = "lookup_index.rs"]
mod lookup_index;
#[path = "membership_hulls.rs"]
mod membership_hulls;
#[path = "memberships.rs"]
mod memberships;
#[path = "memory_breakdown.rs"]
mod memory_breakdown;
#[path = "memory_release.rs"]
mod memory_release;
#[path = "metro_components.rs"]
mod metro_components;
#[path = "move_gesture.rs"]
mod move_gesture;
#[path = "move_only.rs"]
mod move_only;
#[path = "neighbourhood.rs"]
mod neighbourhood;
#[path = "nested_edges_by_detour.rs"]
mod nested_edges_by_detour;
#[path = "nets.rs"]
mod nets;
#[path = "node_shapes.rs"]
mod node_shapes;
#[path = "now_path.rs"]
mod now_path;
#[path = "objectives.rs"]
mod objectives;
#[path = "octilinear_nested.rs"]
mod octilinear_nested;
#[path = "octilinear_slant.rs"]
mod octilinear_slant;
#[path = "open_end_levels.rs"]
mod open_end_levels;
#[path = "open_ends.rs"]
mod open_ends;
#[path = "open_ends_edge_types.rs"]
mod open_ends_edge_types;
#[path = "option_defaults.rs"]
mod option_defaults;
#[path = "organic_fallback.rs"]
mod organic_fallback;
#[path = "organic_forces.rs"]
mod organic_forces;
#[path = "organic_groups.rs"]
mod organic_groups;
#[path = "organic_hybrid.rs"]
mod organic_hybrid;
#[path = "organic_repair.rs"]
mod organic_repair;
#[path = "organic_start.rs"]
mod organic_start;
#[path = "organic_warm_start.rs"]
mod organic_warm_start;
#[path = "orientation.rs"]
mod orientation;
#[path = "outside_names.rs"]
mod outside_names;
#[path = "overlaps.rs"]
mod overlaps;
#[path = "overlay_1078.rs"]
mod overlay_1078;
#[path = "overlay_add.rs"]
mod overlay_add;
#[path = "overlay_followups.rs"]
mod overlay_followups;
#[path = "overlay_scene.rs"]
mod overlay_scene;
#[path = "overview.rs"]
mod overview;
#[path = "overview_355.rs"]
mod overview_355;
#[path = "overview_bounded_settle.rs"]
mod overview_bounded_settle;
#[path = "overview_boxes.rs"]
mod overview_boxes;
#[path = "overview_budget.rs"]
mod overview_budget;
#[path = "overview_cache.rs"]
mod overview_cache;
#[path = "overview_colors.rs"]
mod overview_colors;
#[path = "overview_containment.rs"]
mod overview_containment;
#[path = "overview_cut.rs"]
mod overview_cut;
#[path = "overview_digest.rs"]
mod overview_digest;
#[path = "overview_fill.rs"]
mod overview_fill;
#[path = "overview_from_record.rs"]
mod overview_from_record;
#[path = "overview_history.rs"]
mod overview_history;
#[path = "overview_index.rs"]
mod overview_index;
#[path = "overview_index_carry.rs"]
mod overview_index_carry;
#[path = "overview_leftovers.rs"]
mod overview_leftovers;
#[path = "overview_lenses.rs"]
mod overview_lenses;
#[path = "overview_merged_edges.rs"]
mod overview_merged_edges;
#[path = "overview_naming.rs"]
mod overview_naming;
#[path = "overview_node_labels.rs"]
mod overview_node_labels;
#[path = "overview_parallel.rs"]
mod overview_parallel;
#[path = "overview_ports.rs"]
mod overview_ports;
#[path = "overview_references.rs"]
mod overview_references;
#[path = "overview_restart.rs"]
mod overview_restart;
#[path = "overview_routes.rs"]
mod overview_routes;
#[path = "overview_rows.rs"]
mod overview_rows;
#[path = "overview_stats.rs"]
mod overview_stats;
#[path = "pack_components.rs"]
mod pack_components;
#[path = "paging.rs"]
mod paging;
#[path = "parallel_straight.rs"]
mod parallel_straight;
#[path = "patch_change.rs"]
mod patch_change;
#[path = "payload_budget.rs"]
mod payload_budget;
#[path = "payload_revision.rs"]
mod payload_revision;
#[path = "peek.rs"]
mod peek;
#[path = "peek_preview.rs"]
mod peek_preview;
#[path = "petri_shapes.rs"]
mod petri_shapes;
#[path = "pin_search.rs"]
mod pin_search;
#[path = "pinned_overlap.rs"]
mod pinned_overlap;
#[path = "pins.rs"]
mod pins;
#[path = "port_corners.rs"]
mod port_corners;
#[path = "port_tracks.rs"]
mod port_tracks;
#[path = "query.rs"]
mod query;
#[path = "query_continuation.rs"]
mod query_continuation;
#[path = "query_exists_bench.rs"]
mod query_exists_bench;
#[path = "query_shape_matrix.rs"]
mod query_shape_matrix;
#[path = "query_store_bench.rs"]
mod query_store_bench;
#[path = "read_budget.rs"]
mod read_budget;
#[path = "reads.rs"]
mod reads;
#[path = "record_lens_state.rs"]
mod record_lens_state;
#[path = "reference.rs"]
mod reference;
#[path = "reference_corpus.rs"]
mod reference_corpus;
#[path = "region_child_ports.rs"]
mod region_child_ports;
#[path = "region_ports.rs"]
mod region_ports;
#[path = "reload_threshold_bench.rs"]
mod reload_threshold_bench;
#[path = "reproduce.rs"]
mod reproduce;
#[path = "route_crossings.rs"]
mod route_crossings;
#[path = "route_kinds.rs"]
mod route_kinds;
#[path = "row_diff.rs"]
mod row_diff;
#[path = "row_kinds.rs"]
mod row_kinds;
#[path = "row_lift.rs"]
mod row_lift;
#[path = "row_pages.rs"]
mod row_pages;
#[path = "row_pages_bench.rs"]
mod row_pages_bench;
#[path = "rows.rs"]
mod rows;
#[path = "scene_difference_cap.rs"]
mod scene_difference_cap;
#[path = "scene_route_ends.rs"]
mod scene_route_ends;
#[path = "scope.rs"]
mod scope;
#[path = "scope_autopage.rs"]
mod scope_autopage;
#[path = "scope_default.rs"]
mod scope_default;
#[path = "scope_evict.rs"]
mod scope_evict;
#[path = "scope_expand.rs"]
mod scope_expand;
#[path = "scope_golden.rs"]
mod scope_golden;
#[path = "scope_labels.rs"]
mod scope_labels;
#[path = "scope_lazy.rs"]
mod scope_lazy;
#[path = "scope_page.rs"]
mod scope_page;
#[path = "scope_query_demand.rs"]
mod scope_query_demand;
#[path = "scope_query_page.rs"]
mod scope_query_page;
#[path = "scope_refresh.rs"]
mod scope_refresh;
#[path = "scope_session.rs"]
mod scope_session;
#[path = "scope_subtree.rs"]
mod scope_subtree;
#[path = "scope_subtree_demand.rs"]
mod scope_subtree_demand;
#[path = "scope_visible_budget.rs"]
mod scope_visible_budget;
#[path = "search_cost.rs"]
mod search_cost;
#[path = "separate_containers.rs"]
mod separate_containers;
#[path = "session_cap.rs"]
mod session_cap;
#[path = "session_store.rs"]
mod session_store;
#[path = "shape_change.rs"]
mod shape_change;
#[path = "shape_geometry.rs"]
mod shape_geometry;
#[path = "shared_structure.rs"]
mod shared_structure;
#[path = "side_nodes.rs"]
mod side_nodes;
#[path = "simulate.rs"]
mod simulate;
#[path = "single_pass.rs"]
mod single_pass;
#[path = "single_pass_reversed.rs"]
mod single_pass_reversed;
#[path = "source_delivery.rs"]
mod source_delivery;
#[path = "source_from_record.rs"]
mod source_from_record;
#[path = "source_reads.rs"]
mod source_reads;
#[path = "sparse_repair_grid.rs"]
mod sparse_repair_grid;
#[path = "sparse_stress.rs"]
mod sparse_stress;
#[path = "stable_order.rs"]
mod stable_order;
#[path = "stacked_containers.rs"]
mod stacked_containers;
#[path = "statechart.rs"]
mod statechart;
#[path = "straight_detours.rs"]
mod straight_detours;
#[path = "strategy_switch.rs"]
mod strategy_switch;
#[path = "strategy_values.rs"]
mod strategy_values;
#[path = "structure_cache.rs"]
mod structure_cache;
#[path = "structured_communities.rs"]
mod structured_communities;
#[path = "swimlanes.rs"]
mod swimlanes;
#[path = "text_ports_labels.rs"]
mod text_ports_labels;
#[path = "text_requests.rs"]
mod text_requests;
#[path = "toggle_carry.rs"]
mod toggle_carry;
#[path = "toggle_room.rs"]
mod toggle_room;
#[path = "trace_set.rs"]
mod trace_set;
#[path = "typed_session.rs"]
mod typed_session;
#[path = "uncross_tracks.rs"]
mod uncross_tracks;
#[path = "view_cache.rs"]
mod view_cache;
#[path = "view_catchup.rs"]
mod view_catchup;
#[path = "view_layout_on_demand.rs"]
mod view_layout_on_demand;
#[path = "view_ops.rs"]
mod view_ops;
#[path = "view_props.rs"]
mod view_props;
#[path = "views.rs"]
mod views;
#[path = "work_budget.rs"]
mod work_budget;
