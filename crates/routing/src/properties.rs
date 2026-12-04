//! Property tests of the routing crate (#385), on the harness of `arqlet-testkit`.
//!
//! - `sharing_pairs_equal_all_pairs`: `PreparedRoutes::sharing_pairs` is the set of pairs for which `shares_segment` holds,
//!   found by testing all of them, on generated orthogonal and diagonal routes with `-0.0`, zero-length segments, NaN,
//!   infinities and huge coordinates. Also every prepared test equals its free function.
//! - the sweep of `fixed_tracks::conflicts` is in `fixed_tracks.rs` (it needs that module's private pairwise test).
use super::*;
use arqlet_testkit::{check, geometry, Config};

fn routes(src: &mut arqlet_testkit::Source) -> Vec<Route> {
    let count = src.index(30);
    let orthogonal = src.chance(2, 3);
    let awkward = src.chance(1, 3);
    (0..count)
        .map(|i| {
            let pts = geometry::route(src, orthogonal, awkward, false, 10.0, 12, 6);
            Route::new(
                format!("r{i}"),
                pts.iter().map(|&(x, y)| Point { x, y }).collect(),
            )
        })
        .collect()
}

fn show(routes: &[Route]) -> Vec<Vec<(f64, f64)>> {
    routes
        .iter()
        .map(|r| r.points.iter().map(|p| (p.x, p.y)).collect())
        .collect()
}

#[test]
fn sharing_pairs_equal_all_pairs() {
    check(
        "sharing_pairs_equal_all_pairs",
        Config::cases(2000),
        |src| {
            let routes = routes(src);
            let refs: Vec<&Route> = routes.iter().collect();
            let prepared = PreparedRoutes::new(&refs);
            let mut brute = Vec::new();
            for i in 0..routes.len() {
                for j in i + 1..routes.len() {
                    let free = shares_segment(&routes[i], &routes[j]);
                    if prepared.shares_segment(i, j) != free {
                        return Err(format!(
                            "prepared test differs for {i}, {j}: {:?}",
                            show(&routes)
                        ));
                    }
                    if free {
                        brute.push((i, j));
                    }
                }
            }
            let mut found = prepared.sharing_pairs();
            found.sort_unstable();
            if found == brute {
                Ok(())
            } else {
                Err(format!(
                    "routes {:?}\n  sweep {found:?}\n  all pairs {brute:?}",
                    show(&routes)
                ))
            }
        },
    );
}
