# try-slow-start

Listens only after a 45-second warm-up. Expected: a slow start is not a crash. Either the run waits and tests the endpoint,
or it stops with a message that the app did not start in time and how long it waited. A plain "failed" with no reason is wrong.
