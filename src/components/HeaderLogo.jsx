import { useEffect, useRef } from "react";
import { angleAt, idleDelay, logoOutline, restingOutline, turnDuration } from "../site/logo-star.mjs";

export function HeaderLogo({ href, label }) {
  const link = useRef(null);
  const mark = useRef(null);
  useEffect(() => {
    const element = link.current;
    let turnIndex = 0;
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
          mark.current.setAttribute("d", logoOutline(angleAt(elapsed), turnIndex));
          frame = requestAnimationFrame(draw);
        } else {
          turnIndex++;
          refresh();
        }
      }
      frame = requestAnimationFrame(draw);
    }
    function refresh() {
      cancelAnimationFrame(frame);
      frame = 0;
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
    <svg viewBox="0 0 16 16" fill="#fff" aria-hidden="true">
      <path ref={mark} d={restingOutline} />
    </svg>
  </a>;
}
