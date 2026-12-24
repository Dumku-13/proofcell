# try-values

Made-up values are refused and `proofcell.json` has no `samples`: the tool has to find a value the app accepts.

Expected: redirect.open on `GET /v1/go` (accepts anything starting with "/", so `//host` leaves the site) and
xss.reflected on `GET /v1/chart` (`label`, shown only when `width` is a number). No finding from a live check on
`GET /v2/go` and `GET /v2/chart`. Each baseline note names the value that was accepted.
