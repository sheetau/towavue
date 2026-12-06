# Project desk

Open the shared dashboard with `project-desk open` or this project's `.dashboard/open.ps1`.
From any directory in this project use `project-desk brief`, `project-desk get ID`, `project-desk events --after CURSOR` and `project-desk apply --file OPERATION.json`.
The old `python .dashboard/app.py` commands resolve the same registered ledger.

The project registry and active SQLite files are in `%LOCALAPPDATA%\ProjectDashboard`. Use `project-desk projects` to look up the project ID, and `project-desk backup` for a consistent project snapshot. Use `project-desk backup-all DESTINATION` for the registry and all current ledgers. Existing archives and historical backup paths remain available here. The shared application's README documents the workflow and recovery.
