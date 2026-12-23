# try-crash

Crashes at start: `config/settings.json` does not exist. Expected: the run reports that the app stopped at start, with the
missing module named (`Cannot find module`), and does not report a finding or a pass for `GET /ping`.
