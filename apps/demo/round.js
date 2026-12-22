// Rounded routes for the overview drawings (#1089; provisional). The engine's routes are polylines around the discs in their way
// (`edgeRoutes: "detour"`, #1042; there is no engine option for smoothed routes). The drawing rounds each corner: the path leaves the
// polyline at a distance `d` before the corner and rejoins it `d` after it, along a quadratic curve whose control point is the corner.
// `d` is at most `radius` and at most half of each adjacent segment, so the curve stays inside the triangle of the two cut points and
// the corner, and no part of it leaves the corridor the polyline was searched in. The ends are the route's own points.

/** The SVG path data of `points` (flat `[x0, y0, x1, y1, ...]`) with corners rounded by at most `radius`. */
export function roundedPath(points, radius) {
  const n = points.length / 2;
  if (n < 2) return '';
  const f = v => Math.round(v * 1000) / 1000;
  const at = i => [points[2 * i], points[2 * i + 1]];
  let d = `M ${f(points[0])} ${f(points[1])}`;
  for (let i = 1; i < n - 1; i++) {
    const [px, py] = at(i - 1), [x, y] = at(i), [nx, ny] = at(i + 1);
    const a = Math.hypot(x - px, y - py), b = Math.hypot(nx - x, ny - y);
    if (a === 0 || b === 0) continue;
    const cut = Math.min(radius, a / 2, b / 2);
    d += ` L ${f(x + (px - x) / a * cut)} ${f(y + (py - y) / a * cut)} Q ${f(x)} ${f(y)} ${f(x + (nx - x) / b * cut)} ${f(y + (ny - y) / b * cut)}`;
  }
  return `${d} L ${f(points[2 * n - 2])} ${f(points[2 * n - 1])}`;
}
