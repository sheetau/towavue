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

// Only the six rays of the SVG may be used. A shared ray has the same
// projected endpoints in both arrows, but sits at two different depths.
const hub = 5.8249;
const tips = {
  top: [7.99, 0.33],
  upperRight: [15.545, 1.995],
  lowerRight: [15.545, 15.545],
  lowerLeft: [1.995, 15.545],
  left: [0.33, 7.99],
  upperLeft: [1.48, 1.48],
};

// Junction depth followed by the shaft and two wings of each arrow.
const arrows = [
  [-7.15, ["upperRight", -3], ["upperLeft", -1.57], ["top", -7.92]],
  [-0.35, ["lowerLeft", -0.95], ["left", -4.44], ["lowerRight", 2.12]],
  [7.87, ["top", 0.56], ["upperRight", 4.3], ["upperLeft", 3.54]],
];

// Roll each square section around the shaft, keeping its projected width
// at rest. This exposes more of the side faces during the turn.
function frustum(start, end) {
  const [x, y, z] = end.map((value, i) => value - start[i]);
  const span = Math.hypot(x, y);
  const length = Math.hypot(span, z);
  const u = [-y / span, x / span, 0];
  const v = [-x * z / (span * length), -y * z / (span * length), span / length];
  const roll = Math.tan(32 * Math.PI / 180);
  const diagonals = [
    u.map((value, i) => value + roll * v[i]),
    v.map((value, i) => value - roll * u[i]),
  ];
  function square(center, radius) {
    return diagonals.flatMap(axis => [-radius, radius].map(offset =>
      center.map((value, i) => value + axis[i] * offset)
    ));
  }
  return [...square(start, 0.74), ...square(end, 0.37)];
}

const model = arrows.map(([depth, ...rays]) =>
  rays.map(([name, z]) => frustum([hub, hub, depth], [...tips[name], z]))
);

const pivot = 7.6;
const axis = [0.487, 0.624, 0.611];
const axisLength = Math.hypot(...axis);
const [ax, ay, az] = axis.map(component => component / axisLength);

export function projectArrows(angle) {
  const cos = Math.cos(angle), sin = Math.sin(angle);
  function project([px, py, z]) {
    const x = px - pivot, y = py - pivot;
    const along = (x * ax + y * ay + z * az) * (1 - cos);
    return [
      pivot + cos * x + along * ax + sin * (y * az - z * ay),
      pivot + cos * y + along * ay + sin * (z * ax - x * az),
      cos * z + along * az + sin * (x * ay - y * ax),
    ];
  }
  return model.map(arrow => arrow.map(solid => solid.map(project)));
}

// Counterclockwise from outside the solid. Each square stores opposite
// corners together, so its perimeter runs through 0, 2, 1, 3.
const faces = [
  [0, 3, 1, 2], [4, 6, 5, 7],
  [0, 2, 6, 4], [2, 1, 5, 6], [1, 3, 7, 5], [3, 0, 4, 7],
];

export function logoFrame(angle) {
  const surfaces = [];
  for (const solid of projectArrows(angle).flat()) {
    for (const face of faces) {
      const corners = face.map(i => solid[i]);
      const [a, b, c, d] = corners;
      const ux = b[0] - a[0], uy = b[1] - a[1], uz = b[2] - a[2];
      const vx = d[0] - a[0], vy = d[1] - a[1], vz = d[2] - a[2];
      const nz = ux * vy - uy * vx;
      if (nz <= 1e-9) continue;
      const nx = uy * vz - uz * vy, ny = uz * vx - ux * vz;
      const depth = (a[2] + b[2] + c[2] + d[2]) / 4;
      // A fixed upper-left light. Distant faces are slightly dimmer.
      const light = (0.7 * nz - 0.44 * nx - 0.56 * ny) / Math.hypot(nx, ny, nz);
      const gray = Math.min(255, Math.round(172 + 80 * light + 4 * depth));
      const path = "M" + corners.map(([x, y]) => x.toFixed(4) + "," + y.toFixed(4)).join("L") + "Z";
      surfaces.push({ depth, gray, path });
    }
  }
  surfaces.sort((a, b) => a.depth - b.depth);
  // A single solid underlay avoids antialiasing seams between adjacent faces.
  return {
    outline: surfaces.map(face => face.path).join(""),
    surfaces,
    lighting: Math.min(1, 1 - Math.cos(angle)),
  };
}

export const restingOutline = logoFrame(0).outline;
