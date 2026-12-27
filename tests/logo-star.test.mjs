import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { angleAt, idleDelay, logoOutline, projectCorners, restingOutline, turnDuration } from "../src/site/logo-star.mjs";

const svg = readFileSync(new URL("../public/media/favicon.svg", import.meta.url), "utf8");
const coords = svg.match(/points="([^"]+)"/)[1].split(/\s+/).map(Number);

test("the favicon fits tightly inside a circular mask", () => {
  const [x, y, width, height] = svg.match(/viewBox="([^"]+)"/)[1].split(" ").map(Number);
  assert.equal(width, height);
  let radius = 0;
  for (let i = 0; i < coords.length; i += 2) {
    radius = Math.max(radius, Math.hypot(coords[i] - x - width / 2, coords[i + 1] - y - height / 2));
  }
  assert.ok(radius <= width / 2 && radius > width / 2 - 0.01);
});

function distance([x, y], [u, v]) {
  return Math.hypot(x - u, y - v);
}

function center(points) {
  return [0, 1].map(d => points.reduce((sum, point) => sum + point[d], 0) / points.length);
}

test("the two corners meet at rest and use each favicon ray once", () => {
  const tips = [];
  for (let i = 4; i < coords.length; i += 6) {
    tips.push([(coords[i] + coords[i + 2]) / 2, (coords[i + 1] + coords[i + 3]) / 2]);
  }
  const groups = projectCorners(0).map(corner => {
    assert.ok(distance(center(corner.core), [5.8249, 5.8249]) < 1e-8);
    return corner.tips.map(cap => tips.findIndex(tip => distance(center(cap), tip) < 1e-8));
  });
  // Tip indices follow the outer edges of the favicon in polygon order.
  assert.deepEqual(groups, [[5, 3, 1], [2, 0, 4]]);
});

test("every turn follows the same fixed perspective and tilted axis", () => {
  const samples = [
    [90, [12.8914, 12.2999], [3.8479, -0.5825]],
    [180, [6.0683, 15.7117], [12.5644, 0.9168]],
    [270, [-1.2834, 8.5522], [15.1236, 7.1683]],
  ];
  for (const [degrees, back, front] of samples) {
    const angle = degrees * Math.PI / 180;
    const [a, b] = projectCorners(angle);
    assert.ok(distance(center(a.core), back) < 0.001);
    assert.ok(distance(center(b.core), front) < 0.001);
    assert.equal(logoOutline(angle), logoOutline(angle + 2 * Math.PI));
  }
});

test("the six arms stay joined and inside the header link throughout the turn", () => {
  const scale = 23 / 16;
  for (let i = 0; i < 360; i++) {
    const angle = i * Math.PI / 180;
    const joints = projectCorners(angle).map(corner => center(corner.core));
    const paths = logoOutline(angle).match(/M[^Z]+Z/g);
    assert.equal(paths.length, 6);
    for (const [j, path] of paths.entries()) {
      const [cx, cy] = joints[Math.floor(j / 3)];
      const points = path.slice(1, -1).split("L").map(pair => pair.split(",").map(Number));
      for (const [k, [x, y]] of points.entries()) {
        assert.ok(Math.abs(x - 8) * scale < 19);
        assert.ok(Math.abs(y - 8) * scale < 18);
        // A common winding and an interior joint prevent holes in the SVG fill.
        const [u, v] = points[(k + 1) % points.length];
        assert.ok((u - x) * (cy - y) - (v - y) * (cx - x) >= -0.001);
      }
    }
  }
});

test("one continuous OkColorPicker turn returns to the resting silhouette", () => {
  assert.equal(idleDelay, 3000);
  assert.equal(turnDuration, 1520);
  assert.equal(angleAt(0), 0);
  assert.equal(angleAt(turnDuration / 2), 185 * Math.PI / 180);
  assert.equal(angleAt(turnDuration), 2 * Math.PI);
  for (let t = 1; t <= turnDuration; t++) {
    assert.ok(angleAt(t) > angleAt(t - 1));
  }
  assert.notEqual(logoOutline(Math.PI), restingOutline);
  assert.equal(logoOutline(angleAt(turnDuration)), restingOutline);
});
