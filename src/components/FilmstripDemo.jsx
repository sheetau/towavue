import { useLayoutEffect, useRef, useState } from "react";
import { useEntranceAnimation } from "./useEntranceAnimation";
import { MediaThumbnail } from "./MediaThumbnail";

function bracketBounds(rect, frame, scrollLeft, gap = 10) {
  return {
    left: `${rect.left - frame.left + scrollLeft - gap}px`,
    top: `${rect.top - frame.top - gap}px`,
    width: `${rect.width + gap * 2}px`,
    height: `${rect.height + gap * 2}px`,
  };
}

export function FilmstripDemo({ content, photos }) {
  const [active, setActive] = useState(1);
  const [bounds, setBounds] = useState(null);
  const strip = useRef(null);
  const items = useRef([]);
  const keyboardNavigation = useRef(false);

  useLayoutEffect(() => {
    const measure = () => {
      const root = strip.current;
      const image = items.current[active]?.querySelector("img");
      if (!root || !image) return;
      const frame = root.getBoundingClientRect();
      const rect = image.getBoundingClientRect();
      // On narrow screens the last visible cell may only be a sliver.
      // Use the rightmost complete thumbnail, including its own aspect ratio.
      let start = rect;
      if (!root.dataset.entrance || root.dataset.entrance === "waiting") {
        for (const item of items.current) {
          const candidate = item.querySelector("img").getBoundingClientRect();
          if (candidate.right > frame.right) break;
          if (candidate.left >= frame.left) start = candidate;
        }
      }
      const end = bracketBounds(rect, frame, root.scrollLeft);
      const gap = Math.min(10, frame.right - start.right);
      const contentWidth = root.querySelector(".filmstrip-items").offsetWidth;
      setBounds({
        start: start === rect ? end : bracketBounds(start, frame, root.scrollLeft, gap),
        end,
        captionWidth: `${Math.min(170, contentWidth - parseFloat(end.left) - 4)}px`,
      });
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(strip.current);
    return () => observer.disconnect();
  }, [active, photos]);

  const finishEntrance = useEntranceAnimation(strip, (timing) => {
    const indicator = strip.current.querySelector(".filmstrip-indicator");
    return [indicator.animate([bounds.start, bounds.end], timing)];
  }, { ready: Boolean(bounds), layoutKey: JSON.stringify(bounds) });

  function choose(index) {
    finishEntrance();
    setActive(index);
  }

  function navigate(event, index) {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    keyboardNavigation.current = true;
    const next = event.key === "Home" ? 0 : event.key === "End" ? photos.length - 1 : Math.min(photos.length - 1, Math.max(0, index + (event.key === "ArrowRight" ? 1 : -1)));
    items.current[next]?.focus({ preventScroll: true });
    items.current[next]?.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
  }

  return <div className="filmstrip-demo" role="group" aria-label={content.label}>
    <div className="filmstrip-scroll" ref={strip} data-lenis-prevent-horizontal="">
      <div className="filmstrip-items">
        {photos.map((photo, index) => <div className="filmstrip-cell" key={photo.name}>
          <button ref={(element) => { items.current[index] = element; }} className="filmstrip-item" type="button" aria-pressed={active === index} aria-label={`${index + 1} / ${photos.length}: ${photo.name}`} onPointerEnter={() => { if (!keyboardNavigation.current) choose(index); }} onPointerMove={() => { keyboardNavigation.current = false; choose(index); }} onFocus={() => choose(index)} onClick={() => { keyboardNavigation.current = false; choose(index); }} onKeyDown={(event) => navigate(event, index)}>
            <MediaThumbnail photo={photo} loading="lazy" />
          </button>
        </div>)}
      </div>
      {bounds && <div className="filmstrip-indicator" style={{ ...bounds.end, "--caption-width": bounds.captionWidth }} aria-hidden="true">
        <i /><i /><i /><i />
        <span className="filmstrip-index">{active + 1} / {photos.length}</span>
        <span className="filmstrip-filename">{photos[active].name}</span>
      </div>}
    </div>
  </div>;
}
