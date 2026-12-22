const { DatabaseSync } = require("node:sqlite");

const db = new DatabaseSync(":memory:");
db.exec(`
  CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, role TEXT, token TEXT);
  CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER, item TEXT, total REAL);
  INSERT INTO users VALUES (1,'alice','user','token-alice'),(2,'bob','user','token-bob'),(3,'root','admin','token-root');
  INSERT INTO orders VALUES (1,1,'keyboard',49.0),(2,2,'monitor',199.0);
`);

module.exports = db;
