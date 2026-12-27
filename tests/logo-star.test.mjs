import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { angleAt, idleDelay, logoOutline, projectArrows, restingOutline, turnDuration } from "../src/site/logo-star.mjs";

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

// Opposite corners of a square still share a midpoint after projection.
function midpoint(a, b) {
  return [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
}

// Tip indices follow the order of the six outer edges in the favicon.
const turns = [
  { name: "D", rays: [[0, 2, 1], [4, 3, 5], [1, 0, 2]],
    angle: 143, heads: [[5.4953, 0.4572], [6.5813, 7.1141], [7.8941, 15.1610]] },
  { name: "E", rays: [[0, 2, 1], [4, 3, 5], [1, 0, 5]],
    angle: 149, heads: [[5.1461, 0.6239], [6.6379, 6.8094], [9.0178, 16.6776]] },
  { name: "F", rays: [[4, 3, 2], [2, 3, 5], [0, 1, 5]],
    angle: 192, heads: [[2.3135, 1.2091], [5.9168, 4.8773], [12.6801, 11.7622]] },
  { name: "G", rays: [[2, 1, 3], [1, 2, 0], [5, 4, 0]],
    angle: 187, heads: [[14.5733, 4.1823], [11.3817, 7.3344], [4.1954, 14.4319]] },
];

test("each turn uses its original three arrows and covers all six favicon rays", () => {
  const tips = [];
  for (let i = 4; i < coords.length; i += 6) {
    tips.push([(coords[i] + coords[i + 2]) / 2, (coords[i + 1] + coords[i + 3]) / 2]);
  }
  for (const turn of turns.keys()) {
    const groups = projectArrows(0, turn).map(arrow => arrow.map(spike => {
      assert.ok(distance(midpoint(spike[0], spike[1]), [5.8249, 5.8249]) < 1e-8);
      const end = midpoint(spike[4], spike[5]);
      return tips.findIndex(tip => distance(end, tip) < 1e-8);
    }));
    assert.deepEqual(new Set(groups.flat()), new Set(tips.keys()));
    assert.deepEqual(groups, turns[turn].rays, turns[turn].name);
  }
});

test("D, E, F and G separate at their chosen angles and repeat in order", () => {
  for (const [turn, { name, angle, heads }] of turns.entries()) {
    const radians = angle * Math.PI / 180;
    const arrows = projectArrows(radians, turn);
    for (const [i, arrow] of arrows.entries()) {
      for (const spike of arrow) {
        assert.ok(distance(midpoint(spike[0], spike[1]), heads[i]) < 0.001, name);
      }
    }
    assert.equal(logoOutline(radians, turn), logoOutline(radians, turn + turns.length));
    assert.equal(logoOutline(0, turn), restingOutline);
    assert.equal(logoOutline(2 * Math.PI, turn), restingOutline);
  }
});

test("the three arms overlap at each joint and fit inside the header throughout the turn", () => {
  const scale = 23 / 16;
  for (const turn of turns.keys()) {
    for (let i = 0; i < 360; i++) {
      const angle = i * Math.PI / 180;
      const arrows = projectArrows(angle, turn);
      const paths = logoOutline(angle, turn).match(/M[^Z]+Z/g);
      assert.equal(paths.length, 9);
      for (const [j, path] of paths.entries()) {
        const [shaft] = arrows[Math.floor(j / 3)];
        const [cx, cy] = midpoint(shaft[0], shaft[1]);
        const points = path.slice(1, -1).split("L").map(pair => pair.split(",").map(Number));
        for (const [k, [x, y]] of points.entries()) {
          assert.ok(Math.abs(x - 8) * scale < 15);
          assert.ok(Math.abs(y - 8) * scale < 18);
          // A common winding and an interior joint prevent holes in the SVG fill.
          const [u, v] = points[(k + 1) % points.length];
          assert.ok((u - x) * (cy - y) - (v - y) * (cx - x) >= -0.001);
        }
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
  assert.notEqual(logoOutline(Math.PI, 0), restingOutline);
  assert.equal(logoOutline(angleAt(turnDuration), 0), restingOutline);
});
