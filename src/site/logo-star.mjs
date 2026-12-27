export const idleDelay = 3000;
export const turnDuration = 1520;

// Match the continuous full turn of the OkColorPicker header.
const turnAngles = [0, 4, 20, 53, 112, 185, 262, 311, 342, 355, 360];
const segments = turnAngles.length - 1;

export function angleAt(elapsed) {
  const sample = segments * elapsed / turnDuration;
  const i = Math.min(segments - 1, Math.floor(sample));
  const t = sample - i;
  const a = turnAngles[i], b = turnAngles[i + 1];
  const startSlope = i === 0 ? 0 : (b - turnAngles[i - 1]) / 2;
  const endSlope = i === segments - 1 ? 0 : (turnAngles[i + 2] - a) / 2;
  const degrees = a + (b - a) * t * t * (3 - 2 * t)
    + t * (1 - t) * ((1 - t) * startSlope - t * endSlope);
  return degrees * Math.PI / 180;
}

// The two corners meet at the same point in the front view. The local
// axes run up-left, up-right and toward the viewer.
const hub = 5.8249;
const pivot = 7.4;
const eye = 95;
const heading = 19.5 * Math.PI / 180;
const tilt = 35.5 * Math.PI / 180;
const ax = Math.sin(heading) * Math.cos(tilt);
const ay = Math.cos(heading) * Math.cos(tilt);
const az = Math.sin(tilt);
const section = [[1, 0.48], [-1, -0.48], [-0.48, 1], [0.48, -1]];

// Back-project the logo coordinates once. Only the rotation changes per frame.
function point(x, y, z) {
  const scale = Math.SQRT1_2 * (1 - z / eye);
  return [(2 * pivot - x - y) * scale, (x - y) * scale, z];
}

function corner(depth, ends) {
  const core = [];
  const tips = ends.map(([x, y, z]) => {
    const length = Math.hypot(x - hub, y - hub);
    const dx = (hub - y) / length, dy = (x - hub) / length;
    return section.map(([width, offset]) => {
      core.push(point(hub + 0.74 * width * dx, hub + 0.74 * width * dy, depth + 1.02 * offset));
      return point(x + 0.37 * width * dx, y + 0.37 * width * dy, z + 0.85 * offset);
    });
  });
  return { core, tips };
}

const corners = [
  corner(-8.5, [[15.545, 15.545, -2.55], [0.33, 7.99, -2.13], [7.99, 0.33, -3.4]]),
  corner(8.5, [[1.48, 1.48, 3.68], [15.545, 1.995, 2.98], [1.995, 15.545, 3.83]]),
];

export function projectCorners(angle) {
  const cos = Math.cos(angle), sin = Math.sin(angle);
  function project([u, v, z]) {
    const along = (1 - cos) * (ax * u + ay * v + az * z);
    const x = u * cos + ax * along + sin * (ay * z - az * v);
    const y = v * cos + ay * along + sin * (az * u - ax * z);
    const depth = z * cos + az * along + sin * (ax * v - ay * u);
    const scale = Math.SQRT1_2 / (1 - depth / eye);
    return [pivot + (y - x) * scale, pivot - (x + y) * scale];
  }
  return corners.map(({ core, tips }) => ({
    core: core.map(project),
    tips: tips.map(cap => cap.map(project)),
  }));
}

function cross(a, b, c) {
  return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
}

// Trace the convex silhouette in a consistent winding order. Overlapping
// silhouettes then fill as a single SVG path without seams or internal edges.
function silhouette(points) {
  points.sort(([x, y], [u, v]) => x - u || y - v);
  function chain() {
    const side = [];
    for (const point of points) {
      while (side.length > 1 && cross(side.at(-2), side.at(-1), point) <= 1e-10) side.pop();
      side.push(point);
    }
    side.pop();
    return side;
  }
  const lower = chain();
  points.reverse();
  return "M" + lower.concat(chain()).map(([x, y]) => x.toFixed(4) + "," + y.toFixed(4)).join("L") + "Z";
}

export function logoOutline(angle) {
  // All three arms share the entire core, keeping the joint solid at any angle.
  return projectCorners(angle).map(({ core, tips }) =>
    tips.map(cap => silhouette(core.concat(cap))).join("")
  ).join("");
}

export const restingOutline = logoOutline(0);
