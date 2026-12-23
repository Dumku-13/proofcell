// A project installed with pnpm: its lockfile pins an older express than the range allows,
// an alias, a peer dependency and a package that only runs on macOS.
const express = require('express');
const rateLimit = require('express-rate-limit');
const ms = require('ms-old');

const app = express();
app.use(rateLimit.rateLimit({ windowMs: 60_000, limit: 1000 }));

app.get('/version', (req, res) => {
  res.json({ express: require('express/package.json').version, minute: ms('1m') });
});

app.listen(process.env.PORT || 3000);
