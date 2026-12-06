"""Run the shared ledger suite through the original discovery command."""
from pathlib import Path
import os
import sys

location = Path(os.environ.get("PROJECT_DESK_HOME") or Path(os.environ["LOCALAPPDATA"]) / "ProjectDashboard") / "application.txt"
root = Path(location.read_text(encoding="utf-8").strip())
sys.path.insert(0, str(root))
from test_ledger import LedgerTests
