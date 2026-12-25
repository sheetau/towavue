import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { angleAt, idleDelay, logoFrame, projectArrows, restingOutline, turnDuration } from "../src/site/logo-star.mjs";

test("the favicon fits tightly inside a circular mask", () => {
  const svg = readFileSync(new URL("../public/media/favicon.svg", import.meta.url), "utf8");
  const [x, y, width, height] = svg.match(/viewBox="([^"]+)"/)[1].split(" ").map(Number);
  assert.equal(width, height);
  const coords = svg.match(/points="([^"]+)"/)[1].split(/\s+/).map(Number);
  let radius = 0;
  for (let i = 0; i < coords.length; i += 2) {
    radius = Math.max(radius, Math.hypot(coords[i] - x - width / 2, coords[i + 1] - y - height / 2));
  }
  assert.ok(radius <= width / 2 && radius > width / 2 - 0.01);
});

function distance([x, y], [u, v]) {
  return Math.hypot(x - u, y - v);
}

// Opposite corners of each square still share a midpoint after projection.
function arrowCenters(angle) {
  function midpoint(a, b) {
    return [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
  }
  return projectArrows(angle).map(spikes => [
    midpoint(spikes[0][0], spikes[0][1]),
    ...spikes.map(spike => midpoint(spike[4], spike[5])),
  ]);
}

test("the three heads and three shared barbs align with the favicon at rest", () => {
  const svg = readFileSync(new URL("../public/media/favicon.svg", import.meta.url), "utf8");
  const coords = svg.match(/points="([^"]+)"/)[1].split(/\s+/).map(Number);
  const arrows = arrowCenters(0);
  const [down, right, upperLeft] = arrows;
  assert.ok(distance(down[0], right[0]) < 1e-8);
  assert.ok(distance(right[0], upperLeft[0]) < 1e-8);
  assert.ok(distance(down[2], right[2]) < 1e-8);
  assert.ok(distance(down[3], upperLeft[2]) < 1e-8);
  assert.ok(distance(right[3], upperLeft[3]) < 1e-8);

  const ends = arrows.flatMap(arrow => arrow.slice(1));
  // Each short edge in the original polygon marks one of the six tips.
  for (let i = 4; i < coords.length; i += 6) {
    const tip = [(coords[i] + coords[i + 2]) / 2, (coords[i + 1] + coords[i + 3]) / 2];
    assert.ok(ends.some(end => distance(end, tip) < 1e-8));
  }
});

test("the three junctions separate without spreading beyond the header logo", () => {
  const heads = arrowCenters(Math.PI).map(([head]) => head);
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
