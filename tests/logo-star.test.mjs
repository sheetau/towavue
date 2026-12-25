import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { angleAt, idleDelay, logoFrame, projectArrows, restingOutline, turnDuration } from "../src/site/logo-star.mjs";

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

test("the three arrows use the six favicon rays and share the diagonal wings", () => {
  // The midpoint of each short edge is the tip of one ray.
  const tips = [];
  for (let i = 4; i < coords.length; i += 6) {
    tips.push([(coords[i] + coords[i + 2]) / 2, (coords[i + 1] + coords[i + 3]) / 2]);
  }
  const names = ["upperRight", "top", "upperLeft", "left", "lowerLeft", "lowerRight"];
  assert.equal(tips.length, names.length);
  const groups = projectArrows(0).map(arrow => arrow.map(spike => {
    assert.ok(distance(midpoint(spike[0], spike[1]), [5.8249, 5.8249]) < 1e-8);
    const end = midpoint(spike[4], spike[5]);
    return names[tips.findIndex(tip => distance(end, tip) < 1e-8)];
  }));
  assert.deepEqual(groups, [
    ["top", "upperLeft", "upperRight"],
    ["left", "upperLeft", "lowerLeft"],
    ["lowerRight", "upperRight", "lowerLeft"],
  ]);
});

test("the tilted axis reveals three separate arrows at a quarter turn", () => {
  const arrows = projectArrows(Math.PI / 2);
  const heads = arrows.map(([shaft]) => midpoint(shaft[0], shaft[1]));
  const expected = [[11.008, 10.152], [3.083, 7.742], [7.046, 8.947]];
  for (const [i, head] of heads.entries()) {
    assert.ok(distance(head, expected[i]) < 0.001);
    for (const spike of arrows[i]) {
      assert.ok(distance(midpoint(spike[0], spike[1]), head) < 1e-8);
    }
  }
});

test("the three junctions separate without spreading beyond the header logo", () => {
  const heads = projectArrows(Math.PI).map(([shaft]) => midpoint(shaft[0], shaft[1]));
  for (const [i, head] of heads.entries()) {
    assert.ok(distance(head, heads[(i + 1) % 3]) > 3);
  }
  // The 23px SVG is centered in a 30 × 36px link.
  const scale = 23 / 16;
  for (let i = 0; i < 360; i++) {
    const solids = projectArrows(i * Math.PI / 180).flat();
    assert.equal(solids.length, 9);
    for (const [x, y] of solids.flat()) {
      assert.ok(Math.abs(x - 8) * scale < 15);
      assert.ok(Math.abs(y - 8) * scale < 18);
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
  assert.notEqual(logoFrame(Math.PI).outline, restingOutline);
  assert.equal(logoFrame(angleAt(turnDuration)).outline, restingOutline);
});

test("the mark rests in solid white and shows lit facets during rotation", () => {
  assert.equal(logoFrame(0).lighting, 0);
  assert.equal(logoFrame(2 * Math.PI).lighting, 0);
  const { surfaces, lighting } = logoFrame(Math.PI / 2);
  assert.equal(Math.round(lighting), 1);
  const shades = surfaces.map(face => face.gray);
  assert.ok(Math.max(...shades) - Math.min(...shades) > 60);
  assert.ok(surfaces.every((face, i) => !i || face.depth >= surfaces[i - 1].depth));
});
