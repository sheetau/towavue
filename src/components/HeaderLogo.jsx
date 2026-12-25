import { useEffect, useRef } from "react";
import { angleAt, idleDelay, logoFrame, restingOutline, turnDuration } from "../site/logo-star.mjs";

export function HeaderLogo({ href, label }) {
  const link = useRef(null);
  const mark = useRef(null);
  const shading = useRef(null);
  useEffect(() => {
    const element = link.current;
    const layer = shading.current;
    const reduced = matchMedia("(prefers-reduced-motion: reduce)");
    let visible = false, frame = 0, timer = 0;
    const allowed = () => visible && !document.hidden && !reduced.matches;
    function schedule() {
      clearTimeout(timer);
      if (allowed()) timer = window.setTimeout(turn, idleDelay);
    }
    function turn() {
      if (!allowed() || frame) return;
      clearTimeout(timer);
      const start = performance.now();
      function draw(now) {
        const elapsed = Math.max(0, now - start);
        if (elapsed < turnDuration) {
          const { outline, surfaces, lighting } = logoFrame(angleAt(elapsed));
          mark.current.setAttribute("d", outline);
          layer.setAttribute("opacity", lighting);
          // Reuse the SVG paths as the number of front-facing planes changes.
          surfaces.forEach(({ path, gray }, i) => {
            const face = layer.children[i] ?? layer.appendChild(document.createElementNS(layer.namespaceURI, "path"));
            face.setAttribute("d", path);
            face.setAttribute("fill", `rgb(${gray},${gray},${gray})`);
          });
          for (let i = surfaces.length; i < layer.children.length; i++) {
            layer.children[i].removeAttribute("d");
          }
          frame = requestAnimationFrame(draw);
        } else {
          refresh();
        }
      }
      frame = requestAnimationFrame(draw);
    }
    function refresh() {
      cancelAnimationFrame(frame);
      frame = 0;
      layer.setAttribute("opacity", "0");
      mark.current.setAttribute("d", restingOutline);
      schedule();
    }
    const observer = new IntersectionObserver(([entry]) => {
      visible = entry.isIntersecting;
      refresh();
    });
    observer.observe(element);
    element.addEventListener("pointerenter", turn);
    element.addEventListener("focus", turn);
    document.addEventListener("visibilitychange", refresh);
    reduced.addEventListener("change", refresh);
    return () => {
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      observer.disconnect();
      element.removeEventListener("pointerenter", turn);
      element.removeEventListener("focus", turn);
      document.removeEventListener("visibilitychange", refresh);
      reduced.removeEventListener("change", refresh);
    };
  }, []);

  return <a ref={link} className="site-logo" href={href} aria-label={label}>
    <svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
      <path ref={mark} d={restingOutline} />
      <g ref={shading} opacity="0" />
    </svg>
  </a>;
}
