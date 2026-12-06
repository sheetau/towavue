"""Compatibility entry point for this registered project's shared dashboard."""
from pathlib import Path
import os
import sys

project = Path(__file__).resolve().parents[1]
home = Path(os.environ.get("PROJECT_DESK_HOME") or Path(os.environ["LOCALAPPDATA"]) / "ProjectDashboard")
location = home / "application.txt"
application = Path(location.read_text(encoding="utf-8").strip()) if location.is_file() else project.parent / "project-dashboard"
sys.path.insert(0, str(application))
if __name__ == "__main__":
    from desk import run
    for stream in (sys.stdout, sys.stderr):
        if stream:
            stream.reconfigure(encoding="utf-8")
    import hub
    args = sys.argv[1:]
    if "--db" in args:
        index = args.index("--db") + 1
        if index < len(args) and Path(args[index]).resolve() == project / ".dashboard/state.sqlite":
            args[index] = str(hub.database(hub.for_folder(project)))
    raise SystemExit(run(args, folder=project))
else:
    # Also support older local scripts which import Store or mutate from this file.
    import importlib.util
    spec = importlib.util.spec_from_file_location("shared_ledger", application / "app.py")
    implementation = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(implementation)
    for name in ("Store", "Problem", "mutate", "restore", "encode", "now"):
        globals()[name] = getattr(implementation, name)

    import hub
    ROOT = project / ".dashboard"
    class Store(implementation.Store):
        def __init__(self, path, *args, **kwargs):
            if Path(path).resolve() == ROOT / "state.sqlite":
                path = hub.database(hub.for_folder(project))
            super().__init__(path, *args, **kwargs)
