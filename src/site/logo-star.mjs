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

// Each variant uses the same six rays. Only their grouping, depths and
// rotation axis change. Each row starts with the depth of the shared joint.
const pivot = 7.6;
const hub = 5.8249;
const tips = {
  top: [7.99, 0.33],
  upperRight: [15.545, 1.995],
  lowerRight: [15.545, 15.545],
  lowerLeft: [1.995, 15.545],
  left: [0.33, 7.99],
  upperLeft: [1.48, 1.48],
};

const turns = [
  // D uses the same upper three rays twice, at different depths.
  makeTurn([0.487, 0.624, 0.611], [
    [-7.15, ["upperRight", -3], ["upperLeft", -1.57], ["top", -7.92]],
    [-0.35, ["lowerLeft", -0.95], ["left", -4.44], ["lowerRight", 2.12]],
    [7.87, ["top", 0.56], ["upperRight", 4.3], ["upperLeft", 3.54]],
  ]),
  // E
  makeTurn([0.487, 0.624, 0.611], [
    [-7.06, ["upperRight", -2.69], ["upperLeft", -1.25], ["top", -7.84]],
    [-0.61, ["lowerLeft", -1.17], ["left", -4.69], ["lowerRight", 0.55]],
    [9.68, ["top", -0.05], ["upperRight", 3.91], ["lowerRight", 2.87]],
  ]),
  // F
  makeTurn([0.3907, 0.5268, 0.7548], [
    [-8.72, ["lowerLeft", -2.78], ["left", -8.02], ["upperLeft", -6.1]],
    [-3.52, ["upperLeft", 3.75], ["left", -0.48], ["lowerRight", 2]],
    [6.24, ["upperRight", 3.29], ["top", 7.41], ["lowerRight", 4.37]],
  ]),
  // G
  makeTurn([-0.5578, 0.4611, 0.6901], [
    [-7.39, ["upperLeft", -5.66], ["top", -8.08], ["left", -5.42]],
    [-2.9, ["top", 5.95], ["upperLeft", -0.5], ["upperRight", 0.06]],
    [7.21, ["lowerRight", 0.88], ["lowerLeft", 8.45], ["upperRight", 2.48]],
  ]),
];

// Keep each square cross-section edge-on at rest, so shared rays project
// to the same flat tips even when their depths differ.
function frustum(start, end) {
  const x = end[0] - start[0], y = end[1] - start[1];
  const span = Math.hypot(x, y);
  const u = -y / span, v = x / span;
  const roll = Math.tan(32 * Math.PI / 180);
  function square([cx, cy, z], r) {
    return [[1, roll], [-1, -roll], [-roll, 1], [roll, -1]].map(([width, depth]) =>
      [cx + r * width * u, cy + r * width * v, z + r * depth]
    );
  }
  return [...square(start, 0.74), ...square(end, 0.37)];
}

function makeTurn(axis, arrows) {
  const length = Math.hypot(...axis);
  return {
    axis: axis.map(value => value / length),
    model: arrows.map(([depth, ...rays]) =>
      rays.map(([name, z]) => frustum([hub, hub, depth], [...tips[name], z]))
    ),
  };
}

export function projectArrows(angle, turn) {
  const { model, axis: [ax, ay, az] } = turns[turn % turns.length];
  const cos = Math.cos(angle), sin = Math.sin(angle);
  function project([px, py, z]) {
    const x = px - pivot, y = py - pivot;
    const along = (x * ax + y * ay + z * az) * (1 - cos);
    return [
      pivot + cos * x + along * ax + sin * (y * az - z * ay),
      pivot + cos * y + along * ay + sin * (z * ax - x * az),
    ];
  }
  return model.map(arrow => arrow.map(solid => solid.map(project)));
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

function outline(arrows) {
  return arrows.map(arrow => {
    // Join all three arms to the same solid core instead of leaving
    // three separate end caps at the arrowhead.
    const core = arrow.flatMap(solid => solid.slice(0, 4));
    return arrow.map(solid => silhouette(core.concat(solid.slice(4)))).join("");
  }).join("");
}

export const restingOutline = outline(projectArrows(0, 0));

export function logoOutline(angle, turn) {
  return angle % (2 * Math.PI) === 0 ? restingOutline : outline(projectArrows(angle, turn));
}
