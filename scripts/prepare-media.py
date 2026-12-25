"""Refresh workspace artwork dimensions."""
from pathlib import Path
import json
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
DEST = ROOT / "public/media"
(DEST / "gallery").mkdir(parents=True, exist_ok=True)

# Archive images are prepared independently; preserve the selected catalogue.
photos = json.loads((ROOT / "src/site/gallery.json").read_text(encoding="utf-8"))["photos"]

artwork = {}
for name in ["workspace1", "workspace2", "workspace3", "audio wave"]:
    filename = f"{name.replace(' ', '-')}.png"
    with Image.open(DEST / filename) as image:
        artwork[name] = {"src": filename, "width": image.width, "height": image.height}

(ROOT / "src/site/gallery.json").write_text(json.dumps({"photos": photos, "artwork": artwork}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
print(f"Prepared {len(photos)} gallery images and dimensions for {len(artwork)} artwork files.")
