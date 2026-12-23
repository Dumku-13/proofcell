// Crashes on start: the settings file it loads is not in the project. Fails at require(), before listen().
const express = require("express");
const settings = require("./config/settings.json");

const app = express();
app.get("/ping", (req, res) => res.json({ ok: true, name: settings.name }));
app.listen(process.env.PORT || 3000, () => console.log("try-crash listening"));
