# try-esm

ES module app. `/v1/lookup?host=` puts the host into a shell command (command injection). `/v2/lookup` checks the host name and
runs `echo` with the host as an argument, with no shell.

Expected: cmdi on `GET /v1/lookup` (host). No finding on `GET /v2/lookup`.
