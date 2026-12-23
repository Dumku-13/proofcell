# try-upload

File upload and download. Each area has a flawed `/v1` route and a correct `/v2` twin.

- `POST /v1/upload` stores the file under the client's own name, with no size limit.
- `GET /v1/files/:name` joins the name to the upload folder and sends it: `../` leaves the folder.
- `POST /v2/upload` stores a random name, allows `.png .jpg .txt` only, and limits the size to 1 MiB.
- `GET /v2/files/:id` accepts only a stored id and sends from a fixed root as an attachment.

Expected: `GET /v1/files/:name` reported as path traversal (reads `../package.json` or `../server.js`, outside `uploads`).
`GET /v2/files/:id` must not be reported. Upload: whatever the tool can send is reported; if it cannot send a multipart
body, the note must say so.

The tool cannot send multipart bodies (run 1): both upload routes are reported with "no input that analysis could find".
Known gap to check against the real output, not a pass: `v1` stores `file.originalname` unchanged, so a name with `../` is written outside `uploads`.

`/v2/upload` answers any upload error (malformed multipart, too large, wrong type, no file) with a 400 and a short `code`; no stack trace.
